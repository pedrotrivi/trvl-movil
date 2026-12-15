//! Núcleo del backend de Nebula móvil.
//!
//! `run()` monta la app Tauri v2 y registra los comandos que consume el
//! frontend. En Android este crate se compila como `staticlib`/`cdylib` y
//! `tauri::mobile_entry_point` genera el `JNI_OnLoad` que carga la WebView;
//! en el host de desarrollo lo invoca `src/main.rs`.

mod catalog;
mod catalog_importer;
mod debrid;
mod nebula;
mod discover;
mod env_config;
mod library;
mod media3;
mod player_bridge;
mod release;
mod secrets;
mod settings;
mod stream_proxy;
mod tmdb;
mod trakt;

use debrid::Provider;
use player_bridge::ActiveSourceContext;
use serde::Serialize;
use std::sync::Mutex;
use std::time::Instant;
use stream_proxy::StreamProxy;
use tauri::{AppHandle, Emitter, Manager, State};

struct AppState {
    app: AppHandle,
    proxy: Mutex<Option<StreamProxy>>,
    /// Origen Debrid del vídeo en curso, para renovar el enlace sin salir del reproductor.
    source: Mutex<Option<ActiveSourceContext>>,
    /// Solo tiene valores en builds de desarrollo (ver `env_config::load`).
    env: env_config::EnvFile,
    settings: Mutex<settings::Settings>,
    /// Modo Ahorro de Datos: Media3 carga menos por adelantado (10 s / 25 s).
    data_saver: Mutex<bool>,
}

impl AppState {
    /// Secreto de este dispositivo. El `.env` es un atajo de desarrollo: en
    /// release llega vacío y cada móvil configura lo suyo en Ajustes.
    fn secret(&self, id: &str) -> Option<String> {
        secrets::get(&self.app, id).or_else(|| {
            if let Some(provider) = Provider::from_id(id) {
                return provider
                    .env_keys()
                    .iter()
                    .find_map(|key| self.env.get(key))
                    .map(str::to_string);
            }
            match id {
                secrets::TMDB => self
                    .env
                    .get("VITE_TMDB_API_KEY")
                    .or_else(|| self.env.get("TMDB_API_KEY"))
                    .map(str::to_string),
                _ => None,
            }
        })
    }

    fn services(&self) -> settings::Services {
        self.settings
            .lock()
            .map(|slot| slot.services.clone())
            .unwrap_or_default()
    }

    fn provider_enabled(&self, provider: Provider) -> bool {
        let services = self.services();
        match provider {
            Provider::AllDebrid => services.alldebrid.enabled,
            Provider::RealDebrid => services.realdebrid.enabled,
            Provider::TorBox => services.torbox.enabled,
        }
    }

    /// Aplica un cambio a los ajustes, los persiste y devuelve la versión ya
    /// normalizada. El candado se suelta antes de escribir en disco.
    fn update_settings<F>(&self, edit: F) -> Result<settings::Settings, String>
    where
        F: FnOnce(&mut settings::Settings),
    {
        let mut next = {
            let slot = self.settings.lock().map_err(|err| err.to_string())?;
            slot.clone()
        };
        edit(&mut next);
        let saved = settings::save(&self.app, next)?;
        if let Ok(mut slot) = self.settings.lock() {
            *slot = saved.clone();
        }
        Ok(saved)
    }

    /// Proveedor que resuelve magnets ahora mismo.
    ///
    /// Se respeta el elegido en Ajustes si tiene clave y está activo; si no, se
    /// usa el primero conectado para que un ajuste heredado no deje la app muda.
    fn active_debrid(&self) -> Result<(Provider, String), String> {
        let services = self.services();
        let active = Provider::from_id(&services.debrid.active).unwrap_or(Provider::AllDebrid);

        if self.provider_enabled(active) {
            if let Some(key) = self.secret(active.id()) {
                return Ok((active, key));
            }
        }
        for provider in Provider::ALL {
            if provider != active && self.provider_enabled(provider) {
                if let Some(key) = self.secret(provider.id()) {
                    return Ok((provider, key));
                }
            }
        }

        Err("Conecta AllDebrid, Real-Debrid o TorBox en Ajustes → Servicios".into())
    }

    /// Proveedores con clave, empezando por el elegido en Ajustes.
    ///
    /// Los enlaces de hoster se prueban en cadena: si uno no soporta el hoster
    /// (o falla), se intenta con el siguiente conectado.
    fn debrid_candidates(&self) -> Vec<(Provider, String)> {
        let services = self.services();
        let chosen = Provider::from_id(&services.debrid.active).unwrap_or(Provider::AllDebrid);
        let mut order = vec![chosen];
        order.extend(Provider::ALL.into_iter().filter(|provider| *provider != chosen));
        order
            .into_iter()
            .filter(|provider| self.provider_enabled(*provider))
            .filter_map(|provider| self.secret(provider.id()).map(|key| (provider, key)))
            .collect()
    }

    /// Los enlaces de 1fichier del catálogo Nebula se desbloquean primero con AllDebrid.
    fn debrid_candidates_for(&self, link: &str) -> Vec<(Provider, String)> {
        let mut candidates = self.debrid_candidates();
        let host = debrid::classify(link).1.unwrap_or_default();
        if host.eq_ignore_ascii_case("1fichier") {
            candidates.sort_by_key(|(provider, _)| match provider {
                Provider::AllDebrid => 0,
                _ => 1,
            });
        }
        candidates
    }

    /// Desbloquea un enlace de hoster con el primer proveedor que pueda.
    async fn unlock_verified(&self, link: &str) -> UnlockReport {
        let candidates = self.debrid_candidates_for(link);
        let mut report = UnlockReport::default();
        let mut soft: Option<(Provider, debrid::UnlockedLink)> = None;
        for (provider, key) in candidates {
            match debrid::unlock_hoster_link(provider, &key, link).await {
                Ok(unlocked) => match probe_stream(&unlocked.url).await {
                    Ok(()) => {
                        report.provider = Some(provider);
                        report.unlocked = Some(unlocked);
                        return report;
                    }
                    Err(ProbeFailure::Timeout) => {
                        report
                            .failures
                            .push(format!("{}: el enlace no respondió", provider.label()));
                        soft.get_or_insert((provider, unlocked));
                    }
                    Err(ProbeFailure::Broken(note)) => {
                        report
                            .failures
                            .push(format!("{}: {}", provider.label(), note));
                    }
                },
                Err(err) if err.unsupported() => {
                    report
                        .unsupported
                        .push(format!("{}: {}", provider.label(), err.message));
                }
                Err(err) => report.failures.push(format!("{}: {}", provider.label(), err)),
            }
        }
        if let Some((provider, unlocked)) = soft {
            report.provider = Some(provider);
            report.unlocked = Some(unlocked);
        }
        report
    }

    /// Desbloquea o explica por qué no se puede reproducir.
    async fn unlock_link(&self, link: &str) -> Result<debrid::UnlockedLink, String> {
        if self.debrid_candidates().is_empty() {
            return Err("Conecta AllDebrid, Real-Debrid o TorBox en Ajustes → Servicios".into());
        }
        let report = self.unlock_verified(link).await;
        match report.unlocked {
            Some(unlocked) => Ok(unlocked),
            None if !report.failures.is_empty() => Err(report.failures.join(" · ")),
            None => Err(format!(
                "ningún proveedor soporta ese hoster ({})",
                report.unsupported.join(" · ")
            )),
        }
    }

    /// Perfil de catálogo guardado en Ajustes. El webview solo manda su id.
    fn catalog_profile(&self, id: &str) -> Result<settings::CatalogProfile, String> {
        let id = id.trim();
        if id.is_empty() {
            return Err("indica el catálogo".into());
        }
        self.settings
            .lock()
            .map_err(|err| err.to_string())?
            .catalogs
            .iter()
            .find(|profile| profile.id == id)
            .cloned()
            .ok_or_else(|| format!("no encuentro el catálogo «{id}»: vuelve a añadirlo en Ajustes"))
    }

    /// Credenciales de un catálogo privado. El `.env` solo cuenta en desarrollo;
    /// el catálogo de fábrica usa su `apikey` publishable embebida.
    fn catalog_credentials(&self, profile: &settings::CatalogProfile) -> catalog::Credentials {
        let apikey = secrets::get(&self.app, &secrets::catalog_apikey_id(&profile.id))
            .or_else(|| self.env.get("SUPABASE_ANON_KEY").map(str::to_string))
            .or_else(|| self.env.get("SUPABASE_CATALOG_KEY").map(str::to_string))
            .or_else(|| {
                let key = settings::DEFAULT_CATALOG_APIKEY.trim();
                if !key.is_empty() && settings::is_default_catalog(&profile.url) {
                    Some(key.to_string())
                } else {
                    None
                }
            });
        let token = secrets::get(&self.app, &secrets::catalog_token_id(&profile.id))
            .or_else(|| self.env.get("SUPABASE_CATALOG_TOKEN").map(str::to_string));
        catalog::Credentials { apikey, token }
    }

    fn catalog_auth(&self, profile: &settings::CatalogProfile) -> CatalogAuth {
        let credentials = self.catalog_credentials(profile);
        let apikey_id = secrets::catalog_apikey_id(&profile.id);
        let token_id = secrets::catalog_token_id(&profile.id);
        CatalogAuth {
            apikey: make_status(
                &self.app,
                &apikey_id,
                secrets::get(&self.app, &apikey_id).is_some(),
                credentials.apikey.is_some(),
            ),
            token: make_status(
                &self.app,
                &token_id,
                secrets::get(&self.app, &token_id).is_some(),
                credentials.token.is_some(),
            ),
        }
    }
}

/// Resultado de desbloquear un enlace probando los proveedores en cadena.
#[derive(Default)]
struct UnlockReport {
    provider: Option<Provider>,
    unlocked: Option<debrid::UnlockedLink>,
    /// Hoster que el proveedor no soporta.
    unsupported: Vec<String>,
    /// Desbloqueo o sondeo que falló.
    failures: Vec<String>,
}

enum ProbeFailure {
    /// El CDN no contestó a tiempo: puede ser lentitud puntual.
    Timeout,
    /// El CDN contestó con un error o con una página web.
    Broken(String),
}

/// Pide los primeros 64 bytes del enlace directo para confirmar que sirve
/// vídeo. Evita mandar al reproductor una página de error (y permite probar el
/// siguiente proveedor) sin descargar nada apreciable.
async fn probe_stream(url: &str) -> Result<(), ProbeFailure> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(6))
        .connect_timeout(std::time::Duration::from_secs(4))
        .build()
        .map_err(|err| ProbeFailure::Broken(err.to_string()))?;
    let response = client
        .get(url)
        .header(reqwest::header::RANGE, "bytes=0-63")
        .header(reqwest::header::USER_AGENT, "Nebula/0.1")
        .send()
        .await
        .map_err(|err| {
            if err.is_timeout() {
                ProbeFailure::Timeout
            } else {
                ProbeFailure::Broken(err.to_string())
            }
        })?;
    if !response.status().is_success() {
        return Err(ProbeFailure::Broken(format!(
            "el CDN devolvió HTTP {}",
            response.status().as_u16()
        )));
    }
    let body = response
        .bytes()
        .await
        .map_err(|err| ProbeFailure::Broken(err.to_string()))?;
    if body.first() == Some(&b'<') {
        return Err(ProbeFailure::Broken(
            "el hoster devolvió una página de error en vez del fichero".into(),
        ));
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SecretStatus {
    id: String,
    configured: bool,
    /// `app` (almacenamiento privado del dispositivo), `env` (solo desarrollo) o `null`.
    source: Option<&'static str>,
    masked: Option<String>,
}

fn status_of(state: &AppState, id: &str) -> SecretStatus {
    make_status(&state.app, id, secrets::get(&state.app, id).is_some(), state.secret(id).is_some())
}

/// Estado de un secreto sin revelarlo: solo si existe, de dónde sale y la máscara.
fn make_status(app: &AppHandle, id: &str, stored: bool, fallback: bool) -> SecretStatus {
    let source = if stored {
        Some("app")
    } else if fallback {
        Some("env")
    } else {
        None
    };
    let masked = secrets::masked(app, id).or_else(|| (source == Some("env")).then(|| "••••".to_string()));
    SecretStatus {
        id: id.to_string(),
        configured: source.is_some(),
        source,
        masked,
    }
}

/// Credenciales de un catálogo privado (`apikey` + `Bearer`), solo enmascaradas.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CatalogAuth {
    apikey: SecretStatus,
    token: SecretStatus,
}

// ---------------------------------------------------------------------------
// Ajustes y secretos
// ---------------------------------------------------------------------------

#[tauri::command]
fn settings_get(state: State<'_, AppState>) -> settings::Settings {
    state
        .settings
        .lock()
        .map(|slot| slot.clone())
        .unwrap_or_default()
}

#[tauri::command]
fn settings_save(
    next: settings::Settings,
    state: State<'_, AppState>,
) -> Result<settings::Settings, String> {
    let previous = state
        .settings
        .lock()
        .map(|slot| slot.catalogs.clone())
        .unwrap_or_default();
    let saved = settings::save(&state.app, next)?;

    // Un catálogo borrado no debe dejar sus claves en el almacén.
    for id in settings::removed_catalog_ids(&previous, &saved.catalogs) {
        let _ = secrets::clear(&state.app, &secrets::catalog_apikey_id(&id));
        let _ = secrets::clear(&state.app, &secrets::catalog_token_id(&id));
    }

    if let Ok(mut slot) = state.settings.lock() {
        *slot = saved.clone();
    }
    Ok(saved)
}

#[tauri::command]
fn settings_reset(state: State<'_, AppState>) -> Result<settings::Settings, String> {
    let saved = settings::save(&state.app, settings::Settings::default())?;
    if let Ok(mut slot) = state.settings.lock() {
        *slot = saved.clone();
    }
    Ok(saved)
}

/// Ruta del settings.json, para enseñarla en Ajustes → Acerca de.
#[tauri::command]
fn settings_path(state: State<'_, AppState>) -> Option<String> {
    settings::path(&state.app)
        .ok()
        .map(|path| path.display().to_string())
}

#[tauri::command]
fn secret_status(id: String, state: State<'_, AppState>) -> SecretStatus {
    status_of(&state, &id)
}

#[tauri::command]
fn secret_set(
    id: String,
    value: String,
    state: State<'_, AppState>,
) -> Result<SecretStatus, String> {
    secrets::set(&state.app, &id, &value)?;
    Ok(status_of(&state, &id))
}

#[tauri::command]
fn secret_clear(id: String, state: State<'_, AppState>) -> Result<SecretStatus, String> {
    secrets::clear(&state.app, &id)?;
    Ok(status_of(&state, &id))
}

/// Prueba real contra el proveedor: cuenta, plan y caducidad.
#[tauri::command]
async fn service_test(id: String, state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    if id == secrets::TMDB {
        let key = state
            .secret(secrets::TMDB)
            .ok_or_else(|| "TMDB no está conectado: guarda tu API key".to_string())?;
        return tmdb::check(&key).await;
    }

    let provider = Provider::from_id(&id).ok_or_else(|| format!("servicio desconocido: {id}"))?;
    let key = state.secret(provider.id()).ok_or_else(|| {
        format!(
            "{} no está conectado: guarda su API key en Ajustes → Servicios",
            provider.label()
        )
    })?;

    let account = debrid::account(provider, &key).await?;
    Ok(serde_json::json!({
        "ok": true,
        "account": account.username,
        "email": account.email,
        "plan": account.plan,
        "premium": account.premium,
        "expires": account.expires_at,
        "detail": format!("{} responde correctamente", provider.label()),
    }))
}

#[tauri::command]
async fn tmdb_request(
    path: String,
    params: Option<std::collections::HashMap<String, String>>,
    state: State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let key = state.secret(secrets::TMDB).ok_or_else(|| {
        "TMDB no está configurado: añade tu API key en Ajustes → Servicios".to_string()
    })?;
    let params: Vec<(String, String)> = params.unwrap_or_default().into_iter().collect();
    tmdb::request(&path, &params, &key).await
}

// ---------------------------------------------------------------------------
// Reproducción
// ---------------------------------------------------------------------------

fn is_remote(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

fn is_magnet(url: &str) -> bool {
    url.to_ascii_lowercase().starts_with("magnet:")
}

/// Los manifiestos HLS/DASH se pasan directos a Media3.
fn is_manifest(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let path = lower.split(['?', '#']).next().unwrap_or(&lower);
    path.ends_with(".m3u8") || path.ends_with(".mpd")
}

/// Decodifica `%XX` sin dependencias (los enlaces de Debrid suelen ir en claro).
fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = &value[index + 1..index + 3];
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Nombre legible a partir de una URL (magnet: `dn=`, http(s): último segmento).
fn display_name_from(url: &str) -> Option<String> {
    if is_magnet(url) {
        let after = url.split_once("dn=")?.1;
        let name = after.split(['&', '#']).next()?;
        let name = percent_decode(&name.replace('+', " "));
        return (!name.trim().is_empty()).then(|| name.trim().to_string());
    }
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let last = path.rsplit('/').next()?.trim();
    if last.is_empty() || !last.contains('.') {
        return None;
    }
    Some(percent_decode(last))
}

fn info_hash_of(magnet: &str) -> Option<String> {
    let lower = magnet.to_ascii_lowercase();
    let start = lower.find("btih:")? + "btih:".len();
    let hash: String = magnet[start..]
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric())
        .collect();
    (!hash.is_empty()).then_some(hash.to_ascii_lowercase())
}

/// El CDN de AllDebrid, TorBox y Real-Debrid entrega un https con el token en
/// la propia URL. Solo hace falta el proxy si cada `Range` exige `Authorization`.
fn requires_segment_authorization(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.contains("authorization=") || lower.contains("header=authorization")
}

fn remember_source(state: &AppState, ctx: ActiveSourceContext) {
    if let Ok(mut slot) = state.source.lock() {
        *slot = Some(ctx);
    }
}

/// Un `player_load` de la URL que acaba de resolver Debrid conserva el origen.
fn bind_playback_url(state: &AppState, url: &str) {
    let Ok(mut slot) = state.source.lock() else {
        return;
    };
    match slot.as_mut() {
        Some(ctx) if ctx.playback_url == url => {
            ctx.retry_count = 0;
            ctx.last_retry_at = None;
            ctx.stable_position_ms = 0;
            ctx.via_proxy = false;
        }
        _ if is_remote(url) => *slot = Some(ActiveSourceContext::hoster(url, url)),
        _ => *slot = None,
    }
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn note_playback_progress(app: &AppHandle, position_ms: u64) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let Ok(mut slot) = state.source.lock() else {
        return;
    };
    if let Some(ctx) = slot.as_mut() {
        player_bridge::note_stable_playback(ctx, position_ms, Instant::now());
    }
}

/// Carga una URL ya resuelta. Un http(s) normal va directo a Media3. El proxy
/// local solo envuelve enlaces que piden `Authorization` en cada rango.
async fn play_url(url: &str, title: Option<&str>, state: &AppState) -> Result<(), String> {
    if stream_proxy::is_lazy_playback(url) {
        let _ = state.app.emit("player://status", "Abriendo el enlace del proveedor…");
    }
    let resolved = stream_proxy::resolve_lazy_url(url)?;
    let url = resolved.as_str();
    let mut replacement = None;
    let target = if is_remote(url) && !is_manifest(url) && requires_segment_authorization(url) {
        let proxy = StreamProxy::start(url.to_string(), 64 * 1024 * 1024)?;
        let local = proxy.local_url();
        // Un CDN que no responde deja el reproductor en 0:00 sin decir nada: el
        // hilo vigila el primer fallo del proxy y lo publica como estado.
        let errors = proxy.error_slot();
        let app = state.app.clone();
        std::thread::spawn(move || {
            for _ in 0..600 {
                std::thread::sleep(std::time::Duration::from_millis(500));
                let found = errors.lock().ok().and_then(|slot| slot.clone());
                if let Some(err) = found {
                    let _ = app.emit(
                        "player://error",
                        format!("El servidor del vídeo no responde: {err}"),
                    );
                    return;
                }
            }
        });
        replacement = Some(proxy);
        if let Ok(mut slot) = state.source.lock() {
            if let Some(ctx) = slot.as_mut() {
                ctx.via_proxy = true;
            }
        }
        local
    } else {
        bind_playback_url(state, url);
        url.to_string()
    };
    let fallback = display_name_from(url);
    eprintln!("player: play_url → {target}");
    let data_saver = state.data_saver.lock().map(|slot| *slot).unwrap_or(false);
    if let Err(err) =
        player_bridge::load_file(&state.app, &target, title.or(fallback.as_deref()), data_saver).await
    {
        eprintln!("player: load_file falló: {err}");
        // El reproductor no aceptó el contenido: se suelta el proxy recién creado.
        *state.proxy.lock().map_err(|err| err.to_string())? = None;
        return Err(err);
    }
    eprintln!("player: load_file OK");
    *state.proxy.lock().map_err(|err| err.to_string())? = replacement;
    Ok(())
}

/// Carga una URL. Si es la página de un hoster (1fichier, Rapidgator,
/// AllDebrid…) la desbloquea antes con el proveedor Debrid activo para pasar
/// al proxy Range un enlace directo de CDN. Los manifiestos HLS/DASH y los
/// archivos locales pasan directos a Media3.
#[tauri::command]
async fn player_load(
    url: String,
    title: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let url = url.trim().to_string();
    if url.is_empty() {
        return Err("indica un archivo o una URL".into());
    }
    if is_magnet(&url) {
        return Err("los enlaces magnet se abren con player_load_magnet".into());
    }

    if debrid::needs_unlock(&url) {
        let _ = state
            .app
            .emit("player://status", "Desbloqueando el enlace del hoster…");
        match state.unlock_link(&url).await {
            Ok(unlocked) => {
                remember_source(
                    &state,
                    ActiveSourceContext::hoster(&url, unlocked.url.clone()),
                );
                let visible = title
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| unlocked.filename.clone());
                return play_url(&unlocked.url, Some(&visible), &state).await;
            }
            Err(note) => {
                let _ = state.app.emit(
                    "player://status",
                    format!("No pude desbloquear el enlace: {note}"),
                );
                return Err(format!(
                    "No pude desbloquear el enlace del hoster: {note}"
                ));
            }
        }
    }

    play_url(&url, title.as_deref(), &state).await
}

/// Pide un enlace Debrid nuevo y lo devuelve para que Media3 lo abra directo.
#[tauri::command]
async fn player_recover_stream(
    position_ms: u64,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let origin = {
        let mut slot = state.source.lock().map_err(|err| err.to_string())?;
        let ctx = slot
            .as_mut()
            .ok_or_else(|| "no hay un enlace Debrid que renovar".to_string())?;
        player_bridge::begin_retry(ctx, position_ms, Instant::now()).map_err(str::to_string)?;
        ctx.origin.clone()
    };
    let _ = state
        .app
        .emit("player://status", "Renovando enlace Debrid…");

    let fresh = match origin {
        player_bridge::SourceOrigin::Magnet {
            info_hash,
            season,
            episode,
            ..
        } => {
            let (provider, key) = state.active_debrid()?;
            let want = debrid::Want::new(season, episode);
            let app = state.app.clone();
            let mut notify = move |message: &str| {
                let _ = app.emit("player://status", message);
            };
            discover::resolve(provider, &key, &info_hash, true, &want, &mut notify)
                .await?
                .url
        }
        player_bridge::SourceOrigin::HosterUrl { url } => {
            let report = state.unlock_verified(&url).await;
            report.unlocked.map(|link| link.url).ok_or_else(|| {
                if report.failures.is_empty() {
                    "ningún proveedor pudo renovar el enlace del hoster".to_string()
                } else {
                    report.failures.join(" · ")
                }
            })?
        }
    };

    if let Ok(mut slot) = state.source.lock() {
        if let Some(ctx) = slot.as_mut() {
            ctx.playback_url = fresh.clone();
            ctx.via_proxy = requires_segment_authorization(&fresh);
        }
    }

    if requires_segment_authorization(&fresh) {
        let started = StreamProxy::start(fresh, 64 * 1024 * 1024)?;
        let local = started.local_url();
        *state.proxy.lock().map_err(|err| err.to_string())? = Some(started);
        return Ok(local);
    }
    if let Ok(mut proxy) = state.proxy.lock() {
        *proxy = None;
    }
    Ok(fresh)
}

/// La reproducción directa falló: el mismo enlace pasa una vez por el proxy.
#[tauri::command]
async fn player_fallback_proxy(
    state: State<'_, AppState>,
) -> Result<String, String> {
    let upstream = {
        let mut slot = state.source.lock().map_err(|err| err.to_string())?;
        let ctx = slot
            .as_mut()
            .ok_or_else(|| "no hay un enlace que pasar por el proxy".to_string())?;
        if ctx.via_proxy {
            return Err("ALREADY_PROXIED".into());
        }
        ctx.via_proxy = true;
        ctx.playback_url.clone()
    };
    let started = StreamProxy::start(upstream, 64 * 1024 * 1024)?;
    let local = started.local_url();
    *state.proxy.lock().map_err(|err| err.to_string())? = Some(started);
    Ok(local)
}

/// Suelta el proxy y el reproductor: al volver del reproductor al catálogo.
#[tauri::command]
async fn player_stop(state: State<'_, AppState>) -> Result<(), String> {
    *state.proxy.lock().map_err(|err| err.to_string())? = None;
    *state.source.lock().map_err(|err| err.to_string())? = None;
    media3::stop_async(&state.app).await;
    Ok(())
}

/// Modo Ahorro de Datos: el siguiente `player_load` usará un `DefaultLoadControl`
/// de 10 s / 25 s en vez del de 15 s / 45 s. El webview lo llama antes de cargar.
#[tauri::command]
fn player_set_data_saver(enabled: bool, state: State<'_, AppState>) -> Result<(), String> {
    let mut slot = state.data_saver.lock().map_err(|err| err.to_string())?;
    *slot = enabled;
    Ok(())
}

/// Estado de la red activa, para decidir si toca bajar la resolución.
#[derive(serde::Serialize)]
struct NetworkStatus {
    /// La conexión es de datos móviles (no Wi-Fi/Ethernet).
    cellular: bool,
    /// Sin límite de datos (Wi-Fi): no hace falta ahorrar.
    unmetered: bool,
}

/// Pregunta a Android por la red activa (`ConnectivityManager`).
///
/// Solo existe de verdad en el móvil; en el host de desarrollo devuelve «sin
/// datos móviles» para que la UI siga funcionando.
#[tauri::command]
async fn player_network_status(app: AppHandle) -> Result<NetworkStatus, String> {
    #[cfg(target_os = "android")]
    {
        let value = media3::call_async(&app, "networkStatus", serde_json::json!({})).await?;
        return Ok(NetworkStatus {
            cellular: value.get("cellular").and_then(|item| item.as_bool()).unwrap_or(false),
            unmetered: value.get("unmetered").and_then(|item| item.as_bool()).unwrap_or(true),
        });
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Ok(NetworkStatus { cellular: false, unmetered: true })
    }
}

/// Abre el selector de archivos y devuelve la ruta del JSON elegido.
///
/// En Android se copia al almacenamiento privado: un `content://` del
/// selector no se puede volver a abrir al recargar el catálogo. Cancelar
/// devuelve `None`.
#[tauri::command]
async fn catalog_pick_file(app: AppHandle) -> Result<Option<String>, String> {
    #[cfg(target_os = "android")]
    {
        let value = media3::call_async(&app, "pickCatalog", serde_json::json!({})).await?;
        let path = value
            .get("path")
            .and_then(|item| item.as_str())
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(str::to_string);
        return Ok(path);
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        pick_json_dialog()
    }
}

/// Selector nativo en el host de desarrollo (el móvil usa el de Android).
#[cfg(not(target_os = "android"))]
fn pick_json_dialog() -> Result<Option<String>, String> {
    #[cfg(windows)]
    {
        let output = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-STA",
                "-Command",
                "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.OpenFileDialog; $d.Filter = 'JSON (*.json)|*.json|Todos los archivos (*.*)|*.*'; $d.Title = 'Catálogo JSON'; if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { [Console]::Out.Write($d.FileName) }",
            ])
            .output()
            .map_err(|err| format!("no pude abrir el selector: {err}"))?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr);
            return Err(format!("no pude abrir el selector: {}", detail.trim()));
        }
        let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return Ok(if path.is_empty() { None } else { Some(path) });
    }
    #[cfg(not(windows))]
    {
        Err("elige el archivo desde el teléfono".into())
    }
}

/// Devuelve el JSON de un catálogo remoto o de un archivo local.
///
/// Con `profile_id`, el backend usa la URL del perfil y sus credenciales del
/// almacén: el webview nunca ve la `apikey` ni el token.
#[tauri::command]
async fn catalog_load(
    source: Option<String>,
    profile_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let (url, credentials) = match profile_id.as_deref().map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => {
            let profile = state.catalog_profile(id)?;
            let credentials = state.catalog_credentials(&profile);
            (profile.url, credentials)
        }
        None => (
            source.unwrap_or_default().trim().to_string(),
            catalog::Credentials::default(),
        ),
    };

    if url.is_empty() {
        return Err("el catálogo no tiene URL: añádela en Ajustes → Catálogo".into());
    }
    let cache_dir = state
        .app
        .path()
        .app_data_dir()
        .ok()
        .map(|dir| dir.join("catalog_cache"));
    catalog::load_with(&url, &credentials, cache_dir.as_deref()).await
}

fn trakt_credentials(state: &AppState) -> Option<(String, String)> {
    let settings = state.settings.lock().ok()?;
    let prefs = &settings.services.trakt;
    if !prefs.enabled {
        return None;
    }
    let client_id = prefs.client_id.trim();
    if client_id.is_empty() {
        return None;
    }
    let token = state.secret(trakt::TOKEN)?;
    let token = token.trim();
    if token.is_empty() {
        return None;
    }
    Some((client_id.to_string(), token.to_string()))
}

/// «Seguir viendo» de Trakt. Lista vacía si la cuenta no está conectada.
#[tauri::command]
async fn trakt_playback(state: State<'_, AppState>) -> Result<Vec<trakt::PlaybackRow>, String> {
    let Some((client_id, token)) = trakt_credentials(&state) else {
        return Ok(Vec::new());
    };
    trakt::playback(&client_id, &token).await
}

/// Scrobble (`start`, `pause` o `stop`). Sin cuenta, no hace nada.
#[tauri::command]
async fn trakt_scrobble(item: trakt::ScrobbleInput, state: State<'_, AppState>) -> Result<(), String> {
    let Some((client_id, token)) = trakt_credentials(&state) else {
        return Ok(());
    };
    trakt::scrobble(&client_id, &token, &item).await
}

/// Biblioteca del usuario (importaciones, seguir viendo, mi lista) en disco.
#[tauri::command]
fn library_load(key: String, state: State<'_, AppState>) -> Result<Option<String>, String> {
    library::load(&state.app, &key)
}

#[tauri::command]
fn library_save(key: String, json: String, state: State<'_, AppState>) -> Result<(), String> {
    library::save(&state.app, &key, &json)
}

#[tauri::command]
fn catalog_auth_status(profile_id: String, state: State<'_, AppState>) -> Result<CatalogAuth, String> {
    let profile = state.catalog_profile(&profile_id)?;
    Ok(state.catalog_auth(&profile))
}

/// Guarda (o borra, con cadena vacía) las credenciales de un catálogo privado.
#[tauri::command]
fn catalog_set_auth(
    profile_id: String,
    apikey: Option<String>,
    token: Option<String>,
    state: State<'_, AppState>,
) -> Result<CatalogAuth, String> {
    let profile = state.catalog_profile(&profile_id)?;
    if let Some(value) = apikey {
        secrets::set(&state.app, &secrets::catalog_apikey_id(&profile.id), &value)?;
    }
    if let Some(value) = token {
        secrets::set(&state.app, &secrets::catalog_token_id(&profile.id), &value)?;
    }
    Ok(state.catalog_auth(&profile))
}

/// Resuelve un magnet con el proveedor activo y lo reproduce a través del
/// proxy Range. La key sale del almacén: el webview nunca la envía.
///
/// `season`/`episode` son el episodio pulsado en la ficha: si el magnet es un
/// pack de temporada, se reproduce ese capítulo y no el archivo más pesado.
#[tauri::command]
async fn player_load_magnet(
    magnet: String,
    title: Option<String>,
    season: Option<u32>,
    episode: Option<u32>,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let magnet = magnet.trim().to_string();
    if !is_magnet(&magnet) {
        return Err("eso no es un enlace magnet".into());
    }

    let (provider, key) = state.active_debrid()?;
    let _ = state
        .app
        .emit("player://status", format!("Resolviendo con {}…", provider.label()));

    let want = debrid::Want::new(season, episode);
    let app = state.app.clone();
    let resolved = debrid::resolve(provider, &key, &magnet, &want, &mut |message| {
        let _ = app.emit("player://status", message.to_string());
    })
    .await?;

    let visible = title
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(&resolved.filename);
    remember_source(
        &state,
        ActiveSourceContext::magnet(
            info_hash_of(&magnet).unwrap_or_default(),
            None,
            season,
            episode,
            resolved.url.clone(),
        ),
    );
    play_url(&resolved.url, Some(visible), &state).await?;
    Ok(resolved.filename)
}

/// Cómo se llama un enlace pegado en la caja de texto. Lo decide Rust con la
/// misma función que usa `player_load` (`debrid::classify`).
#[derive(Serialize)]
struct LinkProbe {
    /// `empty`, `magnet`, `hoster` o `direct`.
    kind: &'static str,
    /// Nombre corto del hoster (`1fichier`, `rapidgator`…) si `kind` es `hoster`.
    hoster: Option<String>,
}

#[tauri::command]
fn detect_link_kind(url: String) -> LinkProbe {
    let (kind, hoster) = debrid::classify(&url);
    LinkProbe { kind: kind.id(), hoster }
}

/// Desbloquea un enlace de hoster (1fichier, Mega, Rapidgator…) con el
/// proveedor Debrid conectado probando en cadena si el primero no soporta el
/// hoster. La key nunca sale del backend.
#[tauri::command]
async fn resolve_debrid_link(
    url: String,
    state: State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let url = url.trim().to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("indica una URL http(s) de un hoster (1fichier, Mega, Rapidgator…)".into());
    }

    if !debrid::needs_unlock(&url) {
        return Ok(serde_json::json!({ "resolved": false }));
    }

    let candidates = state.debrid_candidates();
    if candidates.is_empty() {
        return Ok(serde_json::json!({
            "resolved": false,
            "note": "Conecta AllDebrid, Real-Debrid o TorBox en Ajustes → Servicios: sin cuenta no hay enlace directo que reproducir.",
        }));
    }

    let report = state.unlock_verified(&url).await;
    if let (Some(provider), Some(unlocked)) = (report.provider, report.unlocked) {
        remember_source(
            &state,
            ActiveSourceContext::hoster(&url, unlocked.url.clone()),
        );
        let release = release::parse(&unlocked.filename, "", unlocked.size, &[]);
        return Ok(serde_json::json!({
            "resolved": true,
            "url": unlocked.url,
            "host": unlocked.host,
            "provider": provider.id(),
            "filename": release.filename,
            "sizeBytes": release.size_bytes,
            "sizeLabel": release.size_label,
            "summary": release.summary(),
            "streams": unlocked.streams,
            "release": release,
        }));
    }

    if report.failures.is_empty() {
        Ok(serde_json::json!({
            "resolved": false,
            "note": format!(
                "Hoster no soportado ({}): se reproduce el enlace directo.",
                report.unsupported.join(" · ")
            ),
        }))
    } else {
        Err(report.failures.join(" · "))
    }
}

/// Busca fuentes por título y las marca como cacheadas o no.
///
/// La cadena la completa Rust: TMDB (título → IMDb) → Torrentio (hashes) →
/// TorBox `checkcached` si hay cuenta. Devuelve los candidatos ordenados
/// (cacheado, episodio, idioma, calidad, seeders) para que la UI solo tenga
/// que pintarlos; reproducir es `resolve_source`.
#[tauri::command]
async fn discover_sources(
    options: discover::DiscoverOptions,
    state: State<'_, AppState>,
) -> Result<discover::DiscoverReport, String> {
    let tmdb_key = state.secret(secrets::TMDB).ok_or_else(|| {
        "TMDB no está configurado: añade tu key en Ajustes → Servicios".to_string()
    })?;
    // TorBox solo aporta el distintivo de caché: con AllDebrid o Real-Debrid la
    // búsqueda funciona igual y la resolución la hace el proveedor activo.
    let torbox_key = state.secret(Provider::TorBox.id()).unwrap_or_default();

    let services = state.services();
    let mediafusion = services.mediafusion_url.trim();
    let mediafusion = if mediafusion.is_empty() { None } else { Some(mediafusion) };
    let zilean = services.zilean_url.trim();
    let zilean = if zilean.is_empty() { None } else { Some(zilean) };
    let mut addons: Vec<discover::StreamAddon> = services
        .extra_stremio_addons
        .iter()
        .filter(|addon| addon.enabled && !addon.url.trim().is_empty())
        .map(|addon| discover::StreamAddon {
            name: addon.name.clone(),
            url: addon.url.clone(),
        })
        .collect();
    let aiostreams = services.aiostreams_url.trim();
    if !aiostreams.is_empty() {
        addons.insert(
            0,
            discover::StreamAddon {
                name: "AIOStreams".into(),
                url: aiostreams.to_string(),
            },
        );
    }

    let _ = state.app.emit("player://status", "Buscando fuentes…");
    let alldebrid = state.secret(Provider::AllDebrid.id());
    // app_cache_dir() en vez de app_data_dir(): la caché de fuentes debe ser purgable.
    let cache_dir = state
        .app
        .path()
        .app_cache_dir()
        .ok()
        .map(|dir| dir.join("source_cache"));
    let newznab_key = state.secret("newznab");
    let newznab_url = services.newznab_url.trim();
    let newznab = match newznab_key.as_deref().map(str::trim).filter(|key| !key.is_empty()) {
        Some(key) if !newznab_url.is_empty() => Some((newznab_url, key)),
        _ => None,
    };
    let report = discover::find(
        &tmdb_key,
        &torbox_key,
        options,
        mediafusion,
        alldebrid.as_deref(),
        zilean,
        &addons,
        cache_dir.as_deref(),
        newznab,
        Some(services.debrid.active.as_str()),
    )
    .await?;
    let _ = state.app.emit(
        "player://status",
        format!(
            "{} fuentes para «{}» ({} en caché)",
            report.candidates.len(),
            report.title.name,
            report.cached
        ),
    );
    Ok(report)
}

/// Hashes que el usuario ya tiene en su cuenta de TorBox (`mylist`).
///
/// El panel de fuentes los descarta de los candidatos de `discover_sources`
/// antes de aplicar el cupo por resolución: así un torrent añadido a mano no
/// aparece dos veces. Sin TorBox (o si falla) devuelve una lista vacía.
#[tauri::command]
async fn torbox_account_hashes(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    let Some(key) = state.secret(Provider::TorBox.id()) else {
        return Ok(Vec::new());
    };
    Ok(debrid::torbox_account_hashes(&key).await.unwrap_or_default())
}

/// Lista unificada de la nube Debrid (TorBox torrents/usenet + AllDebrid magnets).
///
/// TorBox consulta en paralelo `torrents/mylist` y `usenet/mylist`; AllDebrid
/// se consulta a la vez que TorBox. Un proveedor sin clave no se consulta. Si
/// uno falla, su error va en `warnings` y no oculta las descargas del otro.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DebridDownloadsReport {
    items: Vec<debrid::DownloadItem>,
    warnings: Vec<String>,
}

#[tauri::command]
async fn list_debrid_downloads(state: State<'_, AppState>) -> Result<DebridDownloadsReport, String> {
    let torbox = state.secret(Provider::TorBox.id());
    let alldebrid = state.secret(Provider::AllDebrid.id());
    let (torbox_result, alldebrid_result) = tokio::join!(
        async {
            match torbox.as_deref() {
                Some(key) => debrid::list_torbox_downloads(key).await,
                None => Ok(Vec::new()),
            }
        },
        async {
            match alldebrid.as_deref() {
                Some(key) => debrid::list_alldebrid_downloads(key).await,
                None => Ok(Vec::new()),
            }
        },
    );

    let mut items = Vec::new();
    let mut warnings = Vec::new();
    match torbox_result {
        Ok(mut list) => items.append(&mut list),
        Err(err) => warnings.push(format!("TorBox: {err}")),
    }
    match alldebrid_result {
        Ok(mut list) => items.append(&mut list),
        Err(err) => warnings.push(format!("AllDebrid: {err}")),
    }

    // Descargando primero, luego listos, luego errores; empate por nombre.
    items.sort_by(|a, b| {
        let rank = |item: &debrid::DownloadItem| match item.status.as_str() {
            "downloading" => 0u8,
            "ready" => 1,
            _ => 2,
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(DebridDownloadsReport { items, warnings })
}

/// Enlace directo de un elemento de la nube, listo para el reproductor.
#[tauri::command]
async fn resolve_debrid_cloud_item(
    provider: String,
    kind: String,
    item_id: String,
    file_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let provider = Provider::from_id(&provider).ok_or_else(|| "proveedor desconocido".to_string())?;
    let key = state
        .secret(provider.id())
        .ok_or_else(|| format!("Conecta {} en Ajustes → Servicios", provider.label()))?;
    let url = debrid::resolve_download(provider, &kind, &item_id, file_id.as_deref(), &key).await?;
    Ok(serde_json::json!({ "url": url }))
}

/// Elimina un elemento de la nube del proveedor indicado.
#[tauri::command]
async fn delete_debrid_cloud_item(
    provider: String,
    kind: String,
    item_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let provider = Provider::from_id(&provider).ok_or_else(|| "proveedor desconocido".to_string())?;
    let key = state
        .secret(provider.id())
        .ok_or_else(|| format!("Conecta {} en Ajustes → Servicios", provider.label()))?;
    debrid::delete_download(provider, &kind, &item_id, &key).await
}

/// Convierte el hash de un candidato en un enlace reproducible con el Debrid
/// activo (AllDebrid, Real-Debrid o TorBox).
///
/// Con `only_cached` (por defecto) no se descarga nada nuevo: si el proveedor
/// no lo tiene en caché, devuelve `NOT_CACHED` y la UI permite elegir otra
/// fuente o pedir la descarga explícitamente con `only_cached: false`.
#[tauri::command]
async fn resolve_source(
    info_hash: String,
    only_cached: Option<bool>,
    season: Option<u32>,
    episode: Option<u32>,
    source_type: Option<String>,
    nzb_url: Option<String>,
    state: State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let app = state.app.clone();
    let mut notify = move |message: &str| {
        let _ = app.emit("player://status", message);
    };
    let only_cached = only_cached.unwrap_or(true);

    // Usenet solo lo resuelve TorBox: el NZB se envía a su caché.
    if source_type.as_deref() == Some("usenet") {
        let nzb = nzb_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .ok_or_else(|| "el NZB no trae enlace".to_string())?;
        let key = state
            .secret(Provider::TorBox.id())
            .ok_or_else(|| "Conecta TorBox en Ajustes → Servicios".to_string())?;
        let want = debrid::Want::new(season, episode);
        let stream = debrid::torbox_resolve_usenet(&key, nzb, only_cached, &want, &mut notify).await?;
        let release = release::parse(&stream.filename, "", stream.size, &[]);
        return Ok(serde_json::json!({
            "provider": Provider::TorBox.id(),
            "url": stream.url,
            "filename": release.filename,
            "sizeBytes": release.size_bytes,
            "sizeLabel": release.size_label,
            "summary": release.summary(),
            "release": release,
        }));
    }

    let (provider, key) = state.active_debrid()?;
    let want = debrid::Want::new(season, episode);
    let stream = discover::resolve(
        provider,
        &key,
        &info_hash,
        only_cached,
        &want,
        &mut notify,
    )
    .await?;
    remember_source(
        &state,
        ActiveSourceContext::magnet(&info_hash, None, season, episode, stream.url.clone()),
    );
    let release = release::parse(&stream.filename, "", stream.size, &[]);
    Ok(serde_json::json!({
        "provider": provider.id(),
        "url": stream.url,
        "filename": release.filename,
        "sizeBytes": release.size_bytes,
        "sizeLabel": release.size_label,
        "summary": release.summary(),
        "release": release,
    }))
}

/// Manda un torrent o NZB sin caché a TorBox o AllDebrid, sin esperar a que
/// termine. Devuelve el id y una etiqueta para pintar el estado en la ficha.
#[tauri::command]
async fn queue_uncached_source(
    info_hash: String,
    source_type: Option<String>,
    nzb_url: Option<String>,
    state: State<'_, AppState>,
) -> Result<serde_json::Value, String> {
    let kind = source_type.unwrap_or_else(|| "torrent".into());
    if kind == "usenet" {
        let nzb = nzb_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .ok_or_else(|| "el NZB no trae enlace".to_string())?;
        let key = state
            .secret(Provider::TorBox.id())
            .ok_or_else(|| "Conecta TorBox en Ajustes → Servicios".to_string())?;
        let id = debrid::torbox_enqueue_usenet(&key, nzb).await?;
        return Ok(serde_json::json!({
            "provider": "torbox",
            "status": "queued",
            "id": id,
            "label": "En cola (TorBox)",
        }));
    }

    let hash = info_hash.trim();
    let magnet = if hash.to_ascii_lowercase().starts_with("magnet:") {
        hash.to_string()
    } else {
        format!("magnet:?xt=urn:btih:{hash}")
    };
    let active = Provider::from_id(&state.services().debrid.active);
    if active == Some(Provider::AllDebrid) {
        if let Some(key) = state.secret(Provider::AllDebrid.id()) {
            let id = debrid::alldebrid_enqueue(&key, &magnet).await?;
            return Ok(serde_json::json!({
                "provider": "alldebrid",
                "status": "queued",
                "id": id,
                "label": "En cola (AllDebrid)",
            }));
        }
    }
    let key = state
        .secret(Provider::TorBox.id())
        .ok_or_else(|| "Conecta TorBox o AllDebrid en Ajustes → Servicios".to_string())?;
    let id = debrid::torbox_enqueue(&key, &magnet).await?;
    Ok(serde_json::json!({
        "provider": "torbox",
        "status": "queued",
        "id": id,
        "label": "En cola (TorBox)",
    }))
}

/// Importa una carpeta compartida de 1Fichier (`/dir/…`) o de MediaFire
/// (`/folder/…`) y devuelve el JSON que el catálogo local guarda.
#[tauri::command]
async fn import_folder(
    url: String,
    tmdb_id: u64,
    kind: Option<String>,
    state: State<'_, AppState>,
) -> Result<catalog_importer::ImportedFolder, String> {
    let kind = catalog_importer::MediaKind::from_id(kind.as_deref());
    let _ = state
        .app
        .emit("player://status", "Leyendo la carpeta compartida…");
    let folder = catalog_importer::import(&url, tmdb_id, kind).await?;
    let message = if !folder.subfolders.is_empty() {
        format!(
            "La carpeta tiene {} subcarpetas: elige cuál importar",
            folder.subfolders.len()
        )
    } else if folder.kind == catalog_importer::MediaKind::Movies.id() {
        format!("Carpeta importada: {} películas", folder.total)
    } else {
        format!(
            "Carpeta importada: {} episodios en {} temporadas",
            folder.total,
            folder.seasons.len()
        )
    };
    let _ = state.app.emit("player://status", message);
    Ok(folder)
}

/// Punto de entrada. En Android lo carga la JVM (`tauri::mobile_entry_point`);
/// en el host de desarrollo lo llama `src/main.rs`.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // Plugin Kotlin de Media3: el vídeo se dibuja detrás de la WebView.
        .plugin(media3::init())
        .setup(|app| {
            let app_handle = app.handle().clone();
            let prefs = settings::load(&app_handle);

            app.manage(AppState {
                app: app_handle.clone(),
                proxy: Mutex::new(None),
                source: Mutex::new(None),
                env: env_config::load(),
                settings: Mutex::new(prefs.clone()),
                data_saver: Mutex::new(false),
            });

            // En Android la WebView ocupa toda la pantalla (inmersiva); aquí no
            // hay ventana de escritorio que dimensionar ni controles de marco.
            let _ = prefs.player.hardware_decoding;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            player_load,
            player_load_magnet,
            player_recover_stream,
            player_fallback_proxy,
            player_stop,
            player_set_data_saver,
            player_network_status,
            discover_sources,
            torbox_account_hashes,
            resolve_source,
            queue_uncached_source,
            list_debrid_downloads,
            resolve_debrid_cloud_item,
            delete_debrid_cloud_item,
            player_bridge::player_toggle_pause,
            player_bridge::player_seek,
            player_bridge::player_set_audio_track,
            player_bridge::player_set_subtitle_track,
            player_bridge::player_set_volume,
            player_bridge::player_set_mute,
            player_bridge::player_set_speed,
            player_bridge::player_set_sub_delay,
            player_bridge::player_set_resize,
            catalog_load,
            catalog_pick_file,
            library_load,
            library_save,
            settings_get,
            settings_save,
            settings_reset,
            settings_path,
            secret_status,
            secret_set,
            secret_clear,
            service_test,
            tmdb_request,
            detect_link_kind,
            resolve_debrid_link,
            nebula::nebula_refresh_catalog,
            nebula::nebula_title_sources,
            nebula::nebula_resolve_uri,
            import_folder,
            catalog_auth_status,
            catalog_set_auth,
            trakt_playback,
            trakt_scrobble
        ])
        .run(tauri::generate_context!())
        .expect("error al arrancar Tauri");
}

#[cfg(test)]
mod tests {
    use super::{probe_stream, ProbeFailure};

    /// Diagnóstico manual contra enlaces reales del proveedor:
    /// `$env:PROBE_URL="https://…"; cargo test --bin trvideos sondea -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "requiere PROBE_URL"]
    async fn sondea_un_enlace_real() {
        let url = std::env::var("PROBE_URL").expect("falta PROBE_URL");
        match probe_stream(&url).await {
            Ok(()) => println!("el enlace entrega vídeo"),
            Err(ProbeFailure::Timeout) => println!("el enlace no respondió"),
            Err(ProbeFailure::Broken(note)) => println!("el enlace está roto: {note}"),
        }
    }
}
