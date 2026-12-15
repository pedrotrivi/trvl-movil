//! Sincronización NBX en el dispositivo. Misma caja que el addon de Kodi:
//! manifiesto Ed25519, sobre AES-128-CTR + HMAC-SHA256, zlib y SQLite.

use aes::Aes128;
use base64::Engine;
use cipher::{KeyIvInit, StreamCipher};
use ctr::Ctr128BE;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use flate2::read::ZlibDecoder;
use hmac::{Hmac, Mac};
use rusqlite::{params_from_iter, Connection, ToSql};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

type HmacSha256 = Hmac<Sha256>;
type Aes128Ctr = Ctr128BE<Aes128>;

const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36";
const B32: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSummary {
    pub updated: bool,
    pub movies: i64,
    pub series: i64,
    pub links: i64,
    pub message: String,
}

#[derive(Clone)]
struct Table {
    name: String,
    cols: Vec<String>,
    seg: i64,
}

struct Boot {
    fpr: String,
    mirrors: Vec<String>,
    key_urls: Vec<String>,
    code: String,
}

pub fn embedded_boot() -> Value {
    serde_json::from_str(include_str!("boot.json")).expect("boot.json")
}

pub async fn refresh(db_path: &Path, boot_json: &Value, mut progress: impl FnMut(&str)) -> Result<SyncSummary, String> {
    let boot = parse_boot(boot_json)?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .no_proxy()
        .build()
        .map_err(|e| format!("cliente HTTP: {e}"))?;

    progress("Comprobando el catálogo…");
    let mut code = if boot.code.is_empty() {
        fetch_remote_code(&client, &boot.key_urls, &boot.fpr).await?
    } else {
        boot.code.clone()
    };

    let cache_dir = db_path
        .parent()
        .unwrap_or(Path::new("."))
        .join("pack");
    let mut fetcher = Fetcher {
        client: client.clone(),
        bases: boot.mirrors.clone(),
        cache_dir: cache_dir.clone(),
        last_hit: Instant::now() - Duration::from_secs(5),
    };

    let (head, body, keys) = match read_manifest(&mut fetcher, &boot.fpr, &code).await {
        Ok(v) => v,
        Err(err) if err.contains("Código no válido") && !boot.key_urls.is_empty() => {
            progress("Obteniendo nueva clave del catálogo…");
            code = fetch_remote_code(&client, &boot.key_urls, &boot.fpr).await?;
            read_manifest(&mut fetcher, &boot.fpr, &code).await?
        }
        Err(err) => return Err(err),
    };

    let local = read_meta(db_path).unwrap_or_default();
    if local.get("source_type").map(String::as_str) == Some("nbx")
        && local.get("nbx_fpr").map(String::as_str) == Some(boot.fpr.as_str())
    {
        let remote_t = json_i64(head.get("t"));
        let local_t = local.get("nbx_t").and_then(|s| s.parse().ok()).unwrap_or(0);
        if remote_t < local_t {
            let (movies, series, links) = counts_file(db_path).unwrap_or((0, 0, 0));
            return Ok(SyncSummary {
                updated: false,
                movies,
                series,
                links,
                message: "El catálogo ya está al día".into(),
            });
        }
    }

    let schema = tables_of(&body)?;
    let same = local.get("source_type").map(String::as_str) == Some("nbx")
        && local.get("nbx_fpr").map(String::as_str) == Some(boot.fpr.as_str())
        && local.get("nbx_gen").map(String::as_str) == Some(&json_string(body.get("g")))
        && local.get("nbx_v").map(String::as_str) == Some(&json_string(body.get("v")));

    let mut local_segs: HashMap<String, String> = if same {
        serde_json::from_str(local.get("nbx_segs").map(String::as_str).unwrap_or("{}")).unwrap_or_default()
    } else {
        HashMap::new()
    };
    let dirty: HashSet<String> = if same {
        serde_json::from_str(local.get("nbx_dirty").map(String::as_str).unwrap_or("[]")).unwrap_or_default()
    } else {
        HashSet::new()
    };
    let local_comp = if same {
        local.get("nbx_comp").and_then(|s| s.parse().ok()).unwrap_or(-1)
    } else {
        -1
    };
    let local_q = if same {
        local.get("nbx_q").and_then(|s| s.parse().ok()).unwrap_or(0)
    } else {
        0
    };

    let segs = body.get("seg").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let deltas_all = body.get("dl").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut want: HashMap<String, Value> = HashMap::new();
    for s in &segs {
        want.insert(format!("{}:{}", json_i64(s.get("t")), json_i64(s.get("k"))), s.clone());
    }
    let comp = json_i64(body.get("c"));
    let (need, drop, deltas, mut new_dirty): (Vec<Value>, Vec<String>, Vec<Value>, HashSet<String>) =
        if comp != local_comp {
            let need = want
                .iter()
                .filter(|(key, s)| local_segs.get(*key).map(String::as_str) != s.get("n").and_then(|v| v.as_str()) || dirty.contains(*key))
                .map(|(_, s)| s.clone())
                .collect();
            let drop = local_segs.keys().filter(|k| !want.contains_key(*k)).cloned().collect();
            (need, drop, deltas_all, HashSet::new())
        } else {
            let need = want
                .iter()
                .filter(|(key, s)| local_segs.get(*key).map(String::as_str) != s.get("n").and_then(|v| v.as_str()))
                .map(|(_, s)| s.clone())
                .collect();
            let drop = local_segs.keys().filter(|k| !want.contains_key(*k)).cloned().collect();
            let deltas = deltas_all
                .into_iter()
                .filter(|d| json_i64(d.get("q")) > local_q)
                .collect();
            (need, drop, deltas, dirty)
        };

    if need.is_empty() && deltas.is_empty() && drop.is_empty() && same {
        let (movies, series, links) = counts_file(db_path).unwrap_or((0, 0, 0));
        let _ = std::fs::remove_dir_all(&cache_dir);
        return Ok(SyncSummary {
            updated: false,
            movies,
            series,
            links,
            message: "El catálogo ya está al día".into(),
        });
    }

    if need.len() + deltas.len() >= 5 {
        progress("Descargando paquete del catálogo…");
        let _ = fetcher.prefetch_archive().await;
    }

    let total = (need.len() + deltas.len()).max(1);
    let mut done = 0usize;
    let write_path = if same {
        db_path.to_path_buf()
    } else {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        db_path.with_extension("sqlite.tmp")
    };
    if !same {
        let _ = std::fs::remove_file(&write_path);
    }
    ensure_opened(&write_path, &schema, &drop, &mut local_segs)?;

    // Cada objeto se aplica en su propia transacción para poder esperar la red entre medias.
    for s in &need {
        done += 1;
        progress(&format!("Descargando el catálogo… {} %", done * 100 / total));
        let obj = fetch_object(&mut fetcher, &keys, s).await?;
        apply_on(&write_path, &schema, &obj, true)?;
        let key = format!("{}:{}", json_i64(s.get("t")), json_i64(s.get("k")));
        if let Some(n) = s.get("n").and_then(|v| v.as_str()) {
            local_segs.insert(key.clone(), n.to_string());
        }
        new_dirty.remove(&key);
    }
    let mut deltas_sorted = deltas;
    deltas_sorted.sort_by_key(|d| json_i64(d.get("q")));
    for d in &deltas_sorted {
        done += 1;
        progress(&format!("Aplicando novedades… {} %", done * 100 / total));
        let obj = fetch_object(&mut fetcher, &keys, d).await?;
        apply_delta_on(&write_path, &schema, &obj, &mut new_dirty)?;
    }

    progress("Guardando el catálogo…");
    let (movies, series, links) = counts_file(&write_path).unwrap_or((0, 0, 0));
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "0".into());
    let mut meta = if same { local.clone() } else { HashMap::new() };
    meta.insert("titles_table".into(), schema.first().map(|t| t.name.clone()).unwrap_or_default());
    meta.insert("movie_links_table".into(), schema.get(1).map(|t| t.name.clone()).unwrap_or_default());
    meta.insert("episode_links_table".into(), schema.get(2).map(|t| t.name.clone()).unwrap_or_default());
    meta.insert("movie_count".into(), movies.to_string());
    meta.insert("series_count".into(), series.to_string());
    meta.insert("link_count".into(), links.to_string());
    meta.insert("imported_at".into(), now.clone());
    meta.insert("source_type".into(), "nbx".into());
    meta.insert("nbx_fpr".into(), boot.fpr.clone());
    meta.insert("nbx_code".into(), code);
    meta.insert("nbx_v".into(), json_string(body.get("v")));
    meta.insert("nbx_gen".into(), json_string(body.get("g")));
    meta.insert("nbx_comp".into(), json_string(body.get("c")));
    meta.insert("nbx_q".into(), json_string(body.get("q")));
    meta.insert("nbx_t".into(), json_i64(head.get("t")).to_string());
    meta.insert(
        "nbx_segs".into(),
        serde_json::to_string(&local_segs).unwrap_or_else(|_| "{}".into()),
    );
    let dirty_list: Vec<&String> = {
        let mut v: Vec<&String> = new_dirty.iter().collect();
        v.sort();
        v
    };
    meta.insert(
        "nbx_dirty".into(),
        serde_json::to_string(&dirty_list).unwrap_or_else(|_| "[]".into()),
    );
    let mut mirrors = boot.mirrors.clone();
    if let Some(extra) = body.get("m").and_then(|v| v.as_array()) {
        for m in extra {
            if let Some(s) = m.as_str() {
                if !mirrors.iter().any(|x| x == s) {
                    mirrors.push(s.to_string());
                }
            }
        }
    }
    meta.insert("nbx_mirrors".into(), serde_json::to_string(&mirrors).unwrap_or_else(|_| "[]".into()));
    meta.insert("nbx_published_at".into(), json_string(body.get("at")));
    write_meta(&write_path, &meta)?;

    if !same {
        if db_path.exists() {
            let _ = std::fs::remove_file(db_path);
        }
        std::fs::rename(&write_path, db_path).map_err(|e| format!("no pude guardar la base: {e}"))?;
    }
    let _ = std::fs::remove_dir_all(&cache_dir);
    progress("Catálogo al día");
    Ok(SyncSummary {
        updated: true,
        movies,
        series,
        links,
        message: "Catálogo sincronizado".into(),
    })
}

fn apply_on(path: &Path, schema: &[Table], seg: &Value, is_segment: bool) -> Result<(), String> {
    let mut conn = Connection::open(path).map_err(|e| e.to_string())?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    if is_segment {
        apply_segment(&tx, schema, seg)?;
    }
    tx.commit().map_err(|e| e.to_string())
}

fn apply_delta_on(path: &Path, schema: &[Table], delta: &Value, dirty: &mut HashSet<String>) -> Result<(), String> {
    let mut conn = Connection::open(path).map_err(|e| e.to_string())?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    apply_delta(&tx, schema, delta, dirty)?;
    tx.commit().map_err(|e| e.to_string())
}

/// El primer borrado de rangos tiene que ocurrir en la misma base.
fn ensure_opened(path: &Path, schema: &[Table], drop: &[String], local_segs: &mut HashMap<String, String>) -> Result<(), String> {
    let mut conn = Connection::open(path).map_err(|e| e.to_string())?;
    conn.execute_batch("PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF;").ok();
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    create_tables(&tx, schema)?;
    for key in drop {
        let mut parts = key.split(':');
        let ti: usize = parts.next().unwrap_or("0").parse().unwrap_or(0);
        let k: i64 = parts.next().unwrap_or("0").parse().unwrap_or(0);
        if let Some(t) = schema.get(ti) {
            let qname = quote(&t.name)?;
            tx.execute(
                &format!("DELETE FROM {qname} WHERE id >= ?1 AND id < ?2"),
                [k * t.seg, (k + 1) * t.seg],
            )
            .map_err(|e| e.to_string())?;
            local_segs.remove(key);
        }
    }
    tx.commit().map_err(|e| e.to_string())
}

pub fn title_catalog_json(db_path: &Path, tmdb_id: i64) -> Result<String, String> {
    if !db_path.is_file() {
        return Err("No hay base de datos de catálogo; sincroniza primero".into());
    }
    let conn = Connection::open(db_path).map_err(|e| e.to_string())?;
    let meta = read_meta(db_path).unwrap_or_default();
    let titles_t = meta.get("titles_table").cloned().unwrap_or_default();
    let movie_t = meta.get("movie_links_table").cloned().unwrap_or_default();
    let episode_t = meta.get("episode_links_table").cloned().unwrap_or_default();
    if titles_t.is_empty() {
        return Err("La base local no parece un catálogo Nebula".into());
    }
    let tq = quote(&titles_t)?;
    let mut title = conn
        .query_row(
            &format!("SELECT id, tmdb_id, media_type, title FROM {tq} WHERE CAST(tmdb_id AS INTEGER) = ?1 LIMIT 1"),
            [tmdb_id],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(2)?, row.get::<_, String>(3)?)),
        )
        .ok();
    if title.is_none() && !movie_t.is_empty() {
        let mq = quote(&movie_t)?;
        title = conn
            .query_row(
                &format!(
                    "SELECT t.id, t.tmdb_id, t.media_type, t.title FROM {tq} t JOIN {mq} l ON l.title_id = t.id WHERE CAST(l.tmdb_id AS INTEGER) = ?1 LIMIT 1"
                ),
                [tmdb_id],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(2)?, row.get::<_, String>(3)?)),
            )
            .ok();
    }
    let Some((title_id, media, name)) = title else {
        return Ok(r#"{"version":1,"entries":[]}"#.into());
    };
    let mut sources = Vec::new();
    if !movie_t.is_empty() {
        let mq = quote(&movie_t)?;
        let mut stmt = conn
            .prepare(&format!("SELECT * FROM {mq} WHERE title_id = ?1 OR CAST(tmdb_id AS INTEGER) = ?2"))
            .map_err(|e| e.to_string())?;
        let cols: Vec<String> = stmt.column_names().iter().map(|s| (*s).to_string()).collect();
        let mut rows = stmt.query([title_id, tmdb_id]).map_err(|e| e.to_string())?;
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            if let Some(src) = link_source(row, &cols, sources.len(), tmdb_id, None, None)? {
                sources.push(src);
            }
        }
    }
    if !episode_t.is_empty() {
        let eq = quote(&episode_t)?;
        let mut stmt = conn
            .prepare(&format!("SELECT * FROM {eq} WHERE title_id = ?1 OR CAST(tmdb_id AS INTEGER) = ?2"))
            .map_err(|e| e.to_string())?;
        let cols: Vec<String> = stmt.column_names().iter().map(|s| (*s).to_string()).collect();
        let mut rows = stmt.query([title_id, tmdb_id]).map_err(|e| e.to_string())?;
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            let season = row_i64(row, &cols, "season");
            let episode = row_i64(row, &cols, "episode");
            if let Some(src) = link_source(row, &cols, sources.len(), tmdb_id, season, episode)? {
                sources.push(src);
            }
        }
    }
    let media_type = if media == "series" { "tv" } else { "movie" };
    let payload = serde_json::json!({
        "version": 1,
        "entries": if sources.is_empty() {
            Vec::<Value>::new()
        } else {
            vec![serde_json::json!({
                "tmdbId": tmdb_id,
                "mediaType": media_type,
                "title": name,
                "sources": sources,
            })]
        }
    });
    Ok(payload.to_string())
}

fn link_source(
    row: &rusqlite::Row,
    cols: &[String],
    index: usize,
    tmdb_id: i64,
    season: Option<i64>,
    episode: Option<i64>,
) -> Result<Option<Value>, String> {
    let uri = row_text(row, cols, "url");
    if uri.is_empty() {
        return Ok(None);
    }
    let id = row_i64(row, cols, "id").unwrap_or(index as i64);
    let mut out = serde_json::json!({
        "id": format!("nbx-{tmdb_id}-{id}"),
        "label": link_label(row, cols, index),
        "quality": first_text(row, cols, &["quality"]),
        "hdr": first_text(row, cols, &["hdr"]),
        "audio": first_text(row, cols, &["audio"]),
        "size": fmt_size(row_i64(row, cols, "file_size").unwrap_or(0)),
        "uri": uri,
    });
    if let Some(season) = season {
        out["season"] = serde_json::json!(season);
    }
    if let Some(episode) = episode {
        out["episode"] = serde_json::json!(episode);
    }
    Ok(Some(out))
}

fn link_label(row: &rusqlite::Row, cols: &[String], index: usize) -> String {
    for key in ["filename", "info", "fragment", "raw_quality", "quality"] {
        let text = row_text(row, cols, key);
        if !text.is_empty() && !matches!(text.to_ascii_lowercase().as_str(), "0" | "sd") {
            return text.chars().take(160).collect();
        }
    }
    format!("Nebula {}", index + 1)
}

fn fmt_size(n: i64) -> String {
    if n <= 0 {
        return "—".into();
    }
    let gib = n as f64 / 1024.0_f64.powi(3);
    if gib >= 10.0 {
        format!("{gib:.1} GB")
    } else if gib >= 1.0 {
        format!("{gib:.2} GB")
    } else {
        format!("{:.0} MB", n as f64 / 1024.0_f64.powi(2))
    }
}

fn row_text(row: &rusqlite::Row, cols: &[String], name: &str) -> String {
    let Some(idx) = cols.iter().position(|c| c == name) else {
        return String::new();
    };
    row.get::<_, String>(idx).unwrap_or_default().trim().to_string()
}

fn row_i64(row: &rusqlite::Row, cols: &[String], name: &str) -> Option<i64> {
    let idx = cols.iter().position(|c| c == name)?;
    row.get::<_, i64>(idx).ok().or_else(|| {
        row.get::<_, f64>(idx).ok().map(|n| n as i64)
    }).or_else(|| row.get::<_, String>(idx).ok().and_then(|s| s.parse().ok()))
}

fn first_text(row: &rusqlite::Row, cols: &[String], names: &[&str]) -> String {
    names.iter().map(|n| row_text(row, cols, n)).find(|s| !s.is_empty()).unwrap_or_default()
}

fn counts_file(path: &Path) -> Result<(i64, i64, i64), String> {
    let meta = read_meta(path).unwrap_or_default();
    let titles = meta.get("titles_table").cloned().unwrap_or_default();
    let movies_t = meta.get("movie_links_table").cloned().unwrap_or_default();
    let episodes_t = meta.get("episode_links_table").cloned().unwrap_or_default();
    if titles.is_empty() {
        return Ok((0, 0, 0));
    }
    let conn = Connection::open(path).map_err(|e| e.to_string())?;
    let tq = quote(&titles)?;
    let movies = if movies_t.is_empty() {
        0
    } else {
        let mq = quote(&movies_t)?;
        conn.query_row(
            &format!("SELECT COUNT(*) FROM {tq} t WHERE t.media_type = 'movie' AND EXISTS (SELECT 1 FROM {mq} l WHERE l.title_id = t.id)"),
            [],
            |r| r.get(0),
        )
        .unwrap_or(0)
    };
    let series = if episodes_t.is_empty() {
        0
    } else {
        let eq = quote(&episodes_t)?;
        conn.query_row(
            &format!("SELECT COUNT(*) FROM {tq} t WHERE t.media_type = 'series' AND EXISTS (SELECT 1 FROM {eq} l WHERE l.title_id = t.id)"),
            [],
            |r| r.get(0),
        )
        .unwrap_or(0)
    };
    let mut links = 0i64;
    if !movies_t.is_empty() {
        let mq = quote(&movies_t)?;
        links += conn.query_row(&format!("SELECT COUNT(*) FROM {mq}"), [], |r| r.get(0)).unwrap_or(0);
    }
    if !episodes_t.is_empty() {
        let eq = quote(&episodes_t)?;
        links += conn.query_row(&format!("SELECT COUNT(*) FROM {eq}"), [], |r| r.get(0)).unwrap_or(0);
    }
    Ok((movies, series, links))
}

fn write_meta(path: &Path, meta: &HashMap<String, String>) -> Result<(), String> {
    let mut conn = Connection::open(path).map_err(|e| e.to_string())?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS _nebula_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL); DELETE FROM _nebula_meta;")
        .map_err(|e| e.to_string())?;
    for (k, v) in meta {
        tx.execute("INSERT INTO _nebula_meta (key, value) VALUES (?1, ?2)", [k, v])
            .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())
}

fn read_meta(path: &Path) -> Option<HashMap<String, String>> {
    if !path.is_file() {
        return None;
    }
    let conn = Connection::open(path).ok()?;
    let mut stmt = conn.prepare("SELECT key, value FROM _nebula_meta").ok()?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).ok()?;
    let mut map = HashMap::new();
    for row in rows.flatten() {
        map.insert(row.0, row.1);
    }
    if map.is_empty() {
        None
    } else {
        Some(map)
    }
}

fn create_tables(conn: &Connection, schema: &[Table]) -> Result<(), String> {
    for t in schema {
        let cols: Vec<String> = t
            .cols
            .iter()
            .map(|c| {
                let q = quote(c)?;
                if c == "id" {
                    Ok(format!("{q} INTEGER PRIMARY KEY"))
                } else {
                    Ok(q)
                }
            })
            .collect::<Result<_, String>>()?;
        let qname = quote(&t.name)?;
        conn.execute_batch(&format!("CREATE TABLE IF NOT EXISTS {qname} ({})", cols.join(", ")))
            .map_err(|e| e.to_string())?;
    }
    if schema.len() >= 3 {
        let a = quote(&schema[0].name)?;
        let b = quote(&schema[1].name)?;
        let c = quote(&schema[2].name)?;
        conn.execute_batch(&format!(
            "CREATE INDEX IF NOT EXISTS _nebula_titles_mt_title ON {a} (media_type, title COLLATE NOCASE);
             CREATE INDEX IF NOT EXISTS _nbx_titles_tmdb ON {a} (media_type, tmdb_id);
             CREATE INDEX IF NOT EXISTS _nbx_movie_title ON {b} (title_id);
             CREATE INDEX IF NOT EXISTS _nbx_ep_title ON {c} (title_id, season, episode);
             CREATE TABLE IF NOT EXISTS _nebula_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);"
        ))
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn apply_segment(conn: &Connection, schema: &[Table], seg: &Value) -> Result<(), String> {
    let ti = json_i64(seg.get("t")) as usize;
    let t = schema.get(ti).ok_or("segmento con tabla desconocida")?;
    let lo = json_i64(seg.get("k")) * t.seg;
    let qname = quote(&t.name)?;
    conn.execute(
        &format!("DELETE FROM {qname} WHERE id >= ?1 AND id < ?2"),
        [lo, lo + t.seg],
    )
    .map_err(|e| e.to_string())?;
    insert_rows(conn, t, seg.get("r"))
}

fn apply_delta(conn: &Connection, schema: &[Table], delta: &Value, dirty: &mut HashSet<String>) -> Result<(), String> {
    if let Some(updates) = delta.get("u").and_then(|v| v.as_array()) {
        for item in updates {
            let pair = item.as_array().ok_or("delta mal formado")?;
            let ti = json_i64(pair.first()) as usize;
            let t = schema.get(ti).ok_or("delta con tabla desconocida")?;
            insert_rows(conn, t, pair.get(1))?;
            if let Some(rows) = pair.get(1).and_then(|v| v.as_array()) {
                for r in rows {
                    if let Some(id) = r.as_array().and_then(|a| a.first()).map(json_i64_val) {
                        dirty.insert(format!("{ti}:{}", id / t.seg.max(1)));
                    }
                }
            }
        }
    }
    if let Some(deletes) = delta.get("d").and_then(|v| v.as_array()) {
        for item in deletes {
            let pair = item.as_array().ok_or("delta mal formado")?;
            let ti = json_i64(pair.first()) as usize;
            let t = schema.get(ti).ok_or("delta con tabla desconocida")?;
            let ids: Vec<i64> = pair
                .get(1)
                .and_then(|v| v.as_array())
                .map(|a| a.iter().map(json_i64_val).collect())
                .unwrap_or_default();
            let qname = quote(&t.name)?;
            for chunk in ids.chunks(500) {
                let marks = vec!["?"; chunk.len()].join(",");
                conn.execute(
                    &format!("DELETE FROM {qname} WHERE id IN ({marks})"),
                    params_from_iter(chunk.iter()),
                )
                .map_err(|e| e.to_string())?;
            }
            for id in &ids {
                dirty.insert(format!("{ti}:{}", id / t.seg.max(1)));
            }
        }
    }
    Ok(())
}

fn insert_rows(conn: &Connection, t: &Table, rows: Option<&Value>) -> Result<(), String> {
    let Some(rows) = rows.and_then(|v| v.as_array()) else {
        return Ok(());
    };
    if rows.is_empty() {
        return Ok(());
    }
    let qname = quote(&t.name)?;
    let ph = vec!["?"; t.cols.len()].join(", ");
    let sql = format!("INSERT OR REPLACE INTO {qname} VALUES ({ph})");
    for row in rows {
        let arr = row.as_array().ok_or("fila del catálogo mal formada")?;
        if arr.len() != t.cols.len() {
            return Err("una fila no coincide con las columnas".into());
        }
        let vals: Vec<SqlVal> = arr.iter().map(SqlVal::from_json).collect();
        conn.execute(&sql, params_from_iter(vals.iter())).map_err(|e| e.to_string())?;
    }
    Ok(())
}

enum SqlVal {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
}

impl SqlVal {
    fn from_json(v: &Value) -> Self {
        match v {
            Value::Null => SqlVal::Null,
            Value::Bool(b) => SqlVal::Int(if *b { 1 } else { 0 }),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    SqlVal::Int(i)
                } else if let Some(f) = n.as_f64() {
                    if f.fract() == 0.0 && f >= i64::MIN as f64 && f <= i64::MAX as f64 {
                        SqlVal::Int(f as i64)
                    } else {
                        SqlVal::Real(f)
                    }
                } else {
                    SqlVal::Text(n.to_string())
                }
            }
            Value::String(s) => SqlVal::Text(s.clone()),
            other => SqlVal::Text(other.to_string()),
        }
    }
}

impl ToSql for SqlVal {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        match self {
            SqlVal::Null => Ok(rusqlite::types::ToSqlOutput::Owned(rusqlite::types::Value::Null)),
            SqlVal::Int(n) => Ok(rusqlite::types::ToSqlOutput::Owned(rusqlite::types::Value::Integer(*n))),
            SqlVal::Real(n) => Ok(rusqlite::types::ToSqlOutput::Owned(rusqlite::types::Value::Real(*n))),
            SqlVal::Text(s) => Ok(rusqlite::types::ToSqlOutput::Owned(rusqlite::types::Value::Text(s.clone()))),
        }
    }
}

fn tables_of(body: &Value) -> Result<Vec<Table>, String> {
    let arr = body.get("schema").and_then(|v| v.as_array()).ok_or("el índice no trae esquema")?;
    let mut out = Vec::new();
    for t in arr {
        let name = t.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let cols = t
            .get("cols")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|c| c.as_str().map(|s| s.to_string())).collect::<Vec<_>>())
            .unwrap_or_default();
        let seg = json_i64(t.get("seg")).max(1);
        if name.is_empty() || cols.is_empty() {
            return Err("esquema del catálogo incompleto".into());
        }
        out.push(Table { name, cols, seg });
    }
    if out.len() < 3 {
        return Err("el catálogo no trae las tres tablas esperadas".into());
    }
    Ok(out)
}

struct Fetcher {
    client: reqwest::Client,
    bases: Vec<String>,
    cache_dir: PathBuf,
    last_hit: Instant,
}

impl Fetcher {
    async fn get(&mut self, path: &str) -> Result<Vec<u8>, String> {
        let cached = self.cache_dir.join(path);
        if cached.is_file() {
            return std::fs::read(&cached).map_err(|e| e.to_string());
        }
        let mut last = "No se pudo descargar (sin espejos)".to_string();
        let bases = self.bases.clone();
        for base in bases {
            match self.get_one(&base, path).await {
                Ok(data) => {
                    if let Some(pos) = self.bases.iter().position(|b| b == &base) {
                        let item = self.bases.remove(pos);
                        self.bases.insert(0, item);
                    }
                    return Ok(data);
                }
                Err(err) => last = err,
            }
        }
        Err(last)
    }

    async fn get_one(&mut self, base: &str, path: &str) -> Result<Vec<u8>, String> {
        let root = if base.ends_with('/') { base.to_string() } else { format!("{base}/") };
        let url = format!("{root}{path}");
        if gitlab_archive_url(base).is_some() {
            let wait = Duration::from_millis(350).saturating_sub(self.last_hit.elapsed());
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
            self.last_hit = Instant::now();
        }
        let resp = self
            .client
            .get(&url)
            .header("User-Agent", UA)
            .send()
            .await
            .map_err(|e| format!("descarga: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("No se pudo descargar (HTTP {})", resp.status().as_u16()));
        }
        resp.bytes().await.map(|b| b.to_vec()).map_err(|e| e.to_string())
    }

    async fn prefetch_archive(&mut self) -> Result<usize, String> {
        let bases = self.bases.clone();
        for base in bases {
            let Some(arch) = gitlab_archive_url(&base) else { continue };
            let resp = match self.client.get(&arch).header("User-Agent", UA).send().await {
                Ok(r) if r.status().is_success() => r,
                _ => continue,
            };
            let bytes = match resp.bytes().await {
                Ok(b) => b,
                Err(_) => continue,
            };
            let _ = std::fs::remove_dir_all(&self.cache_dir);
            std::fs::create_dir_all(self.cache_dir.join("o")).map_err(|e| e.to_string())?;
            let decoder = flate2::read::GzDecoder::new(bytes.as_ref());
            let mut archive = tar::Archive::new(decoder);
            let entries = match archive.entries() {
                Ok(e) => e,
                Err(_) => continue,
            };
            let mut loaded = 0usize;
            for entry in entries {
                let mut entry = match entry {
                    Ok(e) => e,
                    Err(_) => continue,
                };
                let Ok(path) = entry.path() else { continue };
                let rel = path
                    .components()
                    .skip(1)
                    .collect::<PathBuf>()
                    .to_string_lossy()
                    .replace('\\', "/");
                if !rel.starts_with("o/") {
                    continue;
                }
                let dest = self.cache_dir.join(&rel);
                if let Some(parent) = dest.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let mut buf = Vec::new();
                if entry.read_to_end(&mut buf).is_ok() {
                    if File::create(&dest).and_then(|mut f| f.write_all(&buf)).is_ok() {
                        loaded += 1;
                    }
                }
            }
            if loaded > 0 {
                if let Some(pos) = self.bases.iter().position(|b| b == &base) {
                    let item = self.bases.remove(pos);
                    self.bases.insert(0, item);
                }
                return Ok(loaded);
            }
        }
        Ok(0)
    }
}

async fn read_manifest(fetcher: &mut Fetcher, fpr: &str, code: &str) -> Result<(Value, Value, (Vec<u8>, Vec<u8>)), String> {
    let mut best: Option<(Value, String)> = None;
    let mut last = "No se pudo descargar el índice del catálogo".to_string();
    let bases = fetcher.bases.clone();
    for base in bases {
        match fetcher.get_one(&base, fpr).await {
            Ok(raw) => match verify_manifest(&raw, fpr) {
                Ok(head) => {
                    let better = match &best {
                        None => true,
                        Some((prev, _)) => {
                            (json_i64(head.get("t")), json_i64(head.get("q")))
                                > (json_i64(prev.get("t")), json_i64(prev.get("q")))
                        }
                    };
                    if better {
                        best = Some((head, base));
                    }
                }
                Err(err) => last = err,
            },
            Err(err) => last = err,
        }
    }
    let (head, base) = best.ok_or(last)?;
    if let Some(pos) = fetcher.bases.iter().position(|b| b == &base) {
        let item = fetcher.bases.remove(pos);
        fetcher.bases.insert(0, item);
    }
    let (slot, sk) = slot_keys(code);
    let wrap = head
        .get("w")
        .and_then(|w| w.get(&slot))
        .and_then(|v| v.as_str())
        .ok_or("Código no válido o revocado")?;
    let wrap_bytes = b64(wrap)?;
    let data_key = open_box(&sk, &wrap_bytes)?;
    let keys = derive(&data_key);
    let body_box = b64(head.get("b").and_then(|v| v.as_str()).unwrap_or(""))?;
    let plain = unpack(&open_box(&keys, &body_box)?)?;
    let body: Value = serde_json::from_slice(&plain).map_err(|e| format!("índice ilegible: {e}"))?;
    Ok((head, body, keys))
}

async fn fetch_object(fetcher: &mut Fetcher, keys: &(Vec<u8>, Vec<u8>), refer: &Value) -> Result<Value, String> {
    let name = refer.get("n").and_then(|v| v.as_str()).ok_or("objeto sin nombre")?;
    let expect = refer.get("h").and_then(|v| v.as_str()).unwrap_or("");
    let rel = format!("o/{name}");
    let box_bytes = fetcher.get(&rel).await?;
    let hash = hex::encode(&Sha256::digest(&box_bytes)[..16]);
    if hash != expect {
        return Err("Un archivo del catálogo no coincide (espejo dañado)".into());
    }
    let plain = unpack(&open_box(keys, &box_bytes)?)?;
    serde_json::from_slice(&plain).map_err(|e| format!("objeto ilegible: {e}"))
}

async fn fetch_remote_code(client: &reqwest::Client, urls: &[String], fpr: &str) -> Result<String, String> {
    if urls.is_empty() {
        return Err("No hay URLs configuradas para obtener la clave del catálogo".into());
    }
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() / 60).unwrap_or(0);
    let mut best: Option<(String, i64)> = None;
    let mut last = "No se pudo obtener la clave diaria del catálogo".to_string();
    for raw in urls {
        let url = if raw.contains('?') {
            format!("{raw}&_={stamp}")
        } else {
            format!("{raw}?_={stamp}")
        };
        let resp = match client.get(&url).header("User-Agent", UA).send().await {
            Ok(r) => r,
            Err(e) => {
                last = e.to_string();
                continue;
            }
        };
        if !resp.status().is_success() {
            last = format!("No se pudo descargar la clave (HTTP {})", resp.status().as_u16());
            continue;
        }
        let bytes = match resp.bytes().await {
            Ok(b) => b,
            Err(e) => {
                last = e.to_string();
                continue;
            }
        };
        let payload = match verify_manifest(&bytes, fpr) {
            Ok(v) => v,
            Err(e) => {
                last = e;
                continue;
            }
        };
        let code = normalize_code(payload.get("c").and_then(|v| v.as_str()).unwrap_or(""));
        if code.len() != 20 || code.chars().any(|ch| !B32.contains(ch)) {
            last = "La clave recibida no tiene un formato válido".into();
            continue;
        }
        let ts = json_i64(payload.get("ts"));
        if best.as_ref().map(|(_, t)| ts > *t).unwrap_or(true) {
            best = Some((code, ts));
        }
    }
    best.map(|(c, _)| c).ok_or(last)
}

fn verify_manifest(raw: &[u8], fpr: &str) -> Result<Value, String> {
    let outer: Value = serde_json::from_slice(raw).map_err(|_| "El índice del catálogo no es válido".to_string())?;
    let p = b64(outer.get("p").and_then(|v| v.as_str()).unwrap_or(""))?;
    let sig = b64(outer.get("s").and_then(|v| v.as_str()).unwrap_or(""))?;
    let pub_bytes = b64(outer.get("k").and_then(|v| v.as_str()).unwrap_or(""))?;
    let digest = Sha256::digest(&pub_bytes);
    if hex::encode(&digest[..8]) != fpr {
        return Err("El índice no es de este catálogo".into());
    }
    let pk_bytes: [u8; 32] = pub_bytes.as_slice().try_into().map_err(|_| "clave pública inválida".to_string())?;
    let vk = VerifyingKey::from_bytes(&pk_bytes).map_err(|_| "clave pública inválida".to_string())?;
    let sig_bytes: [u8; 64] = sig.as_slice().try_into().map_err(|_| "firma inválida".to_string())?;
    vk.verify(&p, &Signature::from_bytes(&sig_bytes))
        .map_err(|_| "La firma del índice no es válida".to_string())?;
    serde_json::from_slice(&p).map_err(|_| "El índice del catálogo no es válido".into())
}

fn derive(k: &[u8]) -> (Vec<u8>, Vec<u8>) {
    (hm(k, &[b"nbx/enc"])[..16].to_vec(), hm(k, &[b"nbx/mac"]))
}

fn slot_keys(code: &str) -> (String, (Vec<u8>, Vec<u8>)) {
    let c = normalize_code(code).into_bytes();
    let slot = hex::encode(&hm(&c, &[b"nbx/slot-id"])[..6]);
    (slot, derive(&hm(&c, &[b"nbx/slot-key"])))
}

fn open_box(keys: &(Vec<u8>, Vec<u8>), box_bytes: &[u8]) -> Result<Vec<u8>, String> {
    if box_bytes.len() < 32 {
        return Err("Archivo dañado".into());
    }
    let (iv, rest) = box_bytes.split_at(16);
    let (ct, tag) = rest.split_at(rest.len() - 16);
    let mac = hm(&keys.1, &[iv, ct]);
    if mac[..16] != *tag {
        return Err("Archivo dañado o clave incorrecta".into());
    }
    let mut buf = ct.to_vec();
    let key: [u8; 16] = keys.0.as_slice().try_into().map_err(|_| "clave AES inválida".to_string())?;
    let iv16: [u8; 16] = iv.try_into().map_err(|_| "IV inválido".to_string())?;
    let mut cipher = Aes128Ctr::new(&key.into(), &iv16.into());
    cipher.apply_keystream(&mut buf);
    Ok(buf)
}

fn unpack(plain: &[u8]) -> Result<Vec<u8>, String> {
    if plain.len() < 4 {
        return Err("Archivo dañado".into());
    }
    let n = u32::from_be_bytes([plain[0], plain[1], plain[2], plain[3]]) as usize;
    if n > plain.len() - 4 {
        return Err("Archivo dañado".into());
    }
    let mut dec = ZlibDecoder::new(&plain[4..4 + n]);
    let mut out = Vec::new();
    dec.read_to_end(&mut out).map_err(|_| "Archivo dañado".to_string())?;
    Ok(out)
}

fn hm(key: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("hmac");
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().to_vec()
}

fn normalize_code(code: &str) -> String {
    code.trim()
        .to_ascii_uppercase()
        .replace(['-', ' '], "")
        .replace('0', "O")
        .replace('1', "I")
        .replace('8', "B")
}

fn b64(text: &str) -> Result<Vec<u8>, String> {
    base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .map_err(|_| "base64 inválido".into())
}

fn quote(name: &str) -> Result<String, String> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err("Nombre de tabla no válido".into());
    }
    Ok(format!("\"{name}\""))
}

fn json_i64(v: Option<&Value>) -> i64 {
    v.map(json_i64_val).unwrap_or(0)
}

fn json_i64_val(v: &Value) -> i64 {
    v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0)
}

fn json_string(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

fn parse_boot(v: &Value) -> Result<Boot, String> {
    let fpr = v.get("f").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    let mirrors = v
        .get("m")
        .and_then(|x| x.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if fpr.is_empty() || mirrors.is_empty() {
        return Err("sync.json necesita «f» (huella) y «m» (espejos)".into());
    }
    let key_urls = v
        .get("ku")
        .and_then(|x| x.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let code = normalize_code(v.get("c").and_then(|x| x.as_str()).unwrap_or(""));
    Ok(Boot { fpr, mirrors, key_urls, code })
}

fn gitlab_archive_url(base: &str) -> Option<String> {
    let trimmed = base.trim().trim_end_matches('/');
    let marker = "/-/raw/";
    let idx = trimmed.find(marker)?;
    let prefix = &trimmed[..idx];
    let branch = trimmed[idx + marker.len()..].split('/').next().unwrap_or("");
    if branch.is_empty() {
        return None;
    }
    let repo = prefix.rsplit('/').next().unwrap_or("");
    if repo.is_empty() {
        return None;
    }
    Some(format!("{prefix}/-/archive/{branch}/{repo}-{branch}.tar.gz"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "habla con GitLab y con la clave diaria"]
    async fn abre_el_indice_firmado() {
        let boot = embedded_boot();
        let parsed = parse_boot(&boot).expect("boot");
        let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(30)).build().unwrap();
        let code = fetch_remote_code(&client, &parsed.key_urls, &parsed.fpr)
            .await
            .expect("clave diaria");
        let mut fetcher = Fetcher {
            client,
            bases: parsed.mirrors.clone(),
            cache_dir: std::env::temp_dir().join("nebula-index-test"),
            last_hit: Instant::now() - Duration::from_secs(5),
        };
        let (head, body, _) = read_manifest(&mut fetcher, &parsed.fpr, &code)
            .await
            .expect("manifiesto");
        assert!(json_i64(head.get("t")) > 0);
        assert!(body.get("schema").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0) >= 3);
        assert!(!body.get("seg").and_then(|v| v.as_array()).map(|a| a.is_empty()).unwrap_or(true));
    }
}
