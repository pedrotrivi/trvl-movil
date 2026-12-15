mod resolver;
mod sync;

use resolver::{config_from_boot, public_id_from_ref, resolve_public_link, ResolveResult};
use sync::{embedded_boot, refresh, title_catalog_json, SyncSummary};
use tauri::{AppHandle, Emitter, Manager};

fn db_path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("carpeta de la app: {e}"))?
        .join("nebula");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("catalog.sqlite"))
}

fn boot_and_override(app: &AppHandle) -> (serde_json::Value, String) {
    let settings = crate::settings::load(app);
    (embedded_boot(), settings.nebula.resolver_url)
}

#[tauri::command]
pub async fn nebula_refresh_catalog(app: AppHandle) -> Result<SyncSummary, String> {
    let settings = crate::settings::load(&app);
    if !settings.nebula.enabled {
        return Err("Activa Nebula en Ajustes → Catálogo".into());
    }
    let path = db_path(&app)?;
    let (boot, _) = boot_and_override(&app);
    let app_progress = app.clone();
    refresh(&path, &boot, |text| {
        let _ = app_progress.emit("nebula-progress", text);
    })
    .await
}

#[tauri::command]
pub async fn nebula_title_sources(app: AppHandle, tmdb_id: i64) -> Result<String, String> {
    let settings = crate::settings::load(&app);
    if !settings.nebula.enabled {
        return Ok(r#"{"version":1,"entries":[]}"#.into());
    }
    let path = db_path(&app)?;
    if !path.is_file() {
        return Ok(r#"{"version":1,"entries":[]}"#.into());
    }
    title_catalog_json(&path, tmdb_id)
}

#[tauri::command]
pub async fn nebula_resolve_uri(app: AppHandle, uri: String) -> Result<ResolveResult, String> {
    let public_id = public_id_from_ref(&uri).ok_or_else(|| "no es una referencia nebula://".to_string())?;
    let (boot, override_url) = boot_and_override(&app);
    let config = config_from_boot(&boot, &override_url);
    resolve_public_link(&public_id, &config).await
}
