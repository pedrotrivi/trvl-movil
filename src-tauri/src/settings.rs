//! Preferencias por usuario, sin secretos.
//!
//! Se guardan en `app_config_dir()/settings.json` (en Android, el directorio
//! privado de la app: `/data/data/com.nebula/...`). Las API keys viven
//! en `secrets.rs`. La escritura es atómica (temporal + rename) para no dejar
//! un JSON a medias.
//!
//! A diferencia de la versión de escritorio, aquí no hay salida WASAPI,
//! altavoces, passthrough S/PDIF ni ecualización libavfilter: Media3/ExoPlayer
//! negocia la salida con el sistema Android. El reproductor se configura con la
//! decodificación por hardware y el tamaño del búfer, que son los dos mandos
//! que Media3 expone de forma equivalente.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

pub const MAX_CATALOGS: usize = 20;
pub const CACHE_MIN_MIB: u32 = 64;
pub const CACHE_MAX_MIB: u32 = 2048;

/// Formato de `settings.json`. Se sube al migrar valores por defecto.
///
/// - v3: mismo nivel de esquema que la versión de escritorio (servicios,
///   reproductor, catálogos) pero con `PlayerPrefs` móvil.
/// - v4: el catálogo de fábrica (Supabase) viene configurado, para que un móvil
///   recién instalado ya tenga fuentes sin pasar por Ajustes.
/// - v5: repara los ajustes que quedaron guardados **sin ningún origen** (el
///   móvil mostraba «sin fuentes» en todas las carátulas).
/// - v6: un móvil ya instalado recibe los addons de fábrica (Zilean, Comet,
///   AIOStreams) si no había configurado ninguno propio.
/// - v7: se añade PeLis (castellano de España) a los addons de fábrica.
/// - v8: Modo Ahorro de Datos (`maxPlaybackQuality` y `autoLowerOnCellular`).
pub const SETTINGS_VERSION: u32 = 8;

/// Techo de resolución sin límite: la fuente de más calidad disponible.
pub const PLAYBACK_QUALITY_AUTO: &str = "auto";
/// Techos admitidos por el Modo Ahorro de Datos.
pub const PLAYBACK_QUALITIES: [&str; 3] = [PLAYBACK_QUALITY_AUTO, "1080p", "720p"];

/// Catálogo público de la app, configurado de fábrica.
///
/// La URL y la `apikey` viven SOLO aquí: el webview nunca las recibe (solo el
/// id) y la interfaz no muestra este perfil, así que no se puede leer desde la
/// app. El usuario puede añadir sus propios orígenes, que tienen prioridad.
pub const DEFAULT_CATALOG_ID: &str = "cinevault";
/// Vacío en el repositorio. Quien clona el proyecto pone aquí su URL.
pub const DEFAULT_CATALOG_URL: &str = "";
/// Nombre neutro: es lo único de este perfil que puede llegar a la interfaz.
pub const DEFAULT_CATALOG_LABEL: &str = "Catálogo de la app";
/// Vacío en el repositorio. La key se configura en la app o en `.env`.
pub const DEFAULT_CATALOG_APIKEY: &str = "";
/// Vacío en el repositorio. Solo a este host se le inyecta la key de fábrica.
pub const DEFAULT_CATALOG_HOST: &str = "";

/// Perfil del catálogo de fábrica (`enabled`: el usuario puede apagarlo).
pub fn default_catalog() -> CatalogProfile {
    CatalogProfile {
        id: DEFAULT_CATALOG_ID.to_string(),
        url: DEFAULT_CATALOG_URL.to_string(),
        label: DEFAULT_CATALOG_LABEL.to_string(),
        enabled: true,
    }
}

/// ¿La URL es el catálogo de fábrica? Evita mandar nuestra key a otro servidor.
pub fn is_default_catalog(url: &str) -> bool {
    let host = DEFAULT_CATALOG_HOST.trim();
    !host.is_empty() && url.contains(host)
}

pub const DEFAULT_AUDIO_LANG: &str = "es-ES,spa,es,castellano,spanish";
pub const DEFAULT_SUB_LANG: &str = "es-ES,spa,es,castellano,spanish";

/// Instancia Zilean de fábrica, la misma que usa la app de escritorio.
pub const FACTORY_ZILEAN_URL: &str = "https://zileanfortheweebs.midnightignite.me";

/// Addon Comet de fábrica (streaming por torrent, sin clave debrid).
pub const FACTORY_COMET_ADDON: &str = "https://comet.elfhosted.com/eyJtYXhSZXN1bHRzUGVyUmVzb2x1dGlvbiI6MCwibWF4U2l6ZSI6MCwiY2FjaGVkT25seSI6ZmFsc2UsInJlbW92ZVRyYXNoIjp0cnVlLCJyZXN1bHRGb3JtYXQiOlsidGl0bGUiLCJtZXRhZGF0YSIsInNpemUiLCJsYW5ndWFnZXMiXSwiZGVicmlkU2VydmljZSI6InRvcnJlbnQiLCJkZWJyaWRBcGlLZXkiOiIiLCJkZWJyaWRTdHJlYW1Qcm94eVBhc3N3b3JkIjoiIiwibGFuZ3VhZ2VzIjp7InJlcXVpcmVkIjpbXSwiZXhjbHVkZSI6W10sInByZWZlcnJlZCI6W119LCJyZXNvbHV0aW9ucyI6e30sIm9wdGlvbnMiOnsicmVtb3ZlX3JhbmtzX3VuZGVyIjotMTAwMDAwMDAwMDAsImFsbG93X2VuZ2xpc2hfaW5fbGFuZ3VhZ2VzIjpmYWxzZSwicmVtb3ZlX3Vua25vd25fbGFuZ3VhZ2VzIjpmYWxzZX19";

/// Vacío en el repositorio. La instancia y el token los pone quien use la app.
pub const FACTORY_AIOSTREAMS_ADDON: &str = "";

/// Vacío en el repositorio. El token del addon no viaja en el código.
pub const FACTORY_PELIS_ADDON: &str = "";

/// Addons Stremio extra que la app trae de fábrica. Las URLs vacías no se incluyen.
pub fn factory_addons() -> Vec<ExtraAddon> {
    [
        ("PeLis", FACTORY_PELIS_ADDON),
        ("Comet", FACTORY_COMET_ADDON),
        ("AIOStreams", FACTORY_AIOSTREAMS_ADDON),
    ]
    .into_iter()
    .filter(|(_, url)| !url.trim().is_empty())
    .map(|(name, url)| ExtraAddon {
        name: name.into(),
        url: url.to_string(),
        enabled: true,
    })
    .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NebulaSettings {
    pub enabled: bool,
    /// Ruta local a `sync.json`. Vacío = el catálogo embebido en la app.
    pub sync_json_path: String,
    /// Vacío = el resolver del catálogo embebido.
    pub resolver_url: String,
}

impl Default for NebulaSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            sync_json_path: String::new(),
            resolver_url: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub version: u32,
    /// `true` hasta que el usuario termina (o salta) la bienvenida.
    pub first_run: bool,
    pub services: Services,
    pub player: PlayerPrefs,
    /// Orígenes de catálogo JSON que el usuario ha añadido.
    pub catalogs: Vec<CatalogProfile>,
    pub nebula: NebulaSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            first_run: true,
            services: Services::default(),
            player: PlayerPrefs::default(),
            catalogs: if DEFAULT_CATALOG_URL.is_empty() {
                Vec::new()
            } else {
                vec![default_catalog()]
            },
            nebula: NebulaSettings::default(),
        }
    }
}

impl Settings {
    /// v3 → v4: quien ya tenía ajustes guardados recibe el catálogo de fábrica
    /// si no configuró ningún origen propio. v4 → v5: lo mismo aunque el
    /// archivo ya dijera v4 (había instalaciones con la lista vacía).
    fn migrate(&mut self) {
        // Solo entra el catálogo de fábrica al migrar desde versiones
        // anteriores a v6. Mirar `< SETTINGS_VERSION` haría que cada subida de
        // versión resucitara un catálogo que el usuario borró a propósito.
        if self.version < 6 && self.catalogs.is_empty() && !DEFAULT_CATALOG_URL.is_empty() {
            self.catalogs.push(default_catalog());
        }
        // v5 → v6: un móvil ya instalado recibe los addons de fábrica si no
        // configuró ninguno propio. Es idempotente: no se duplican.
        if self.version < 6 {
            if self.services.zilean_url.trim().is_empty() {
                self.services.zilean_url = FACTORY_ZILEAN_URL.to_string();
            }
        }
        // v6 → v7: los addons de fábrica vigentes (hoy también PeLis) se añaden
        // si faltan. Un addon que el usuario ya tenga se deja como está: solo
        // se mira la URL.
        if self.version < 7 {
            let existing: std::collections::HashSet<String> = self
                .services
                .extra_stremio_addons
                .iter()
                .map(|addon| addon.url.trim().trim_end_matches('/').to_string())
                .collect();
            for addon in factory_addons() {
                if !existing.contains(&addon.url) {
                    self.services.extra_stremio_addons.push(addon);
                }
            }
        }
    }

    /// Deja la lista de addons con los de fábrica dentro, siempre.
    ///
    /// Las migraciones por número de versión no bastan: un archivo puede
    /// haberse guardado ya con la versión nueva pero sin el addon (por ejemplo
    /// si el cupo de 8 lo recortó), y entonces el addon nunca llegaría a
    /// añadirse. Se miran las URLs y se ponen los que falten **al principio**,
    /// para que el cupo de `sanitize_addons` no los tire.
    fn ensure_factory_addons(&mut self) {
        let factory = factory_addons();
        let normalise = |url: &str| url.trim().trim_end_matches('/').to_ascii_lowercase();

        // Un addon de fábrica guardado con el nombre en blanco (pasa al pegarlo
        // a mano en Ajustes) se queda con su nombre propio.
        for addon in self.services.extra_stremio_addons.iter_mut() {
            if addon.name.trim().is_empty() {
                if let Some(known) = factory.iter().find(|known| normalise(&known.url) == normalise(&addon.url)) {
                    addon.name = known.name.clone();
                }
            }
        }

        let mut present: std::collections::HashSet<String> = self
            .services
            .extra_stremio_addons
            .iter()
            .map(|addon| normalise(&addon.url))
            .collect();
        let missing: Vec<ExtraAddon> = factory
            .into_iter()
            .filter(|addon| present.insert(normalise(&addon.url)))
            .collect();
        if missing.is_empty() {
            return;
        }
        let mut merged = missing;
        merged.append(&mut self.services.extra_stremio_addons);
        self.services.extra_stremio_addons = merged;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Services {
    pub alldebrid: ServiceToggle,
    pub realdebrid: ServiceToggle,
    pub torbox: ServiceToggle,
    /// Qué servicio resuelve los magnets cuando hay varios conectados.
    pub debrid: DebridPrefs,
    pub tmdb: ServiceToggle,
    /// Base del addon MediaFusion (`https://…`), sin `/stream/…`. Vacía = la instancia pública si hay debrid.
    pub mediafusion_url: String,
    /// Base de AIOStreams (`https://…`). Vacía = no se consulta.
    pub aiostreams_url: String,
    /// Base de una instancia Zilean (`https://…`), sin `/dmm/filtered`. Vacía = no se consulta.
    pub zilean_url: String,
    /// Base Newznab (`https://…/api`). La API key vive en el almacén privado (`newznab`).
    pub newznab_url: String,
    /// Addons Stremio extra. La URL es la base, sin `/stream/…`.
    pub extra_stremio_addons: Vec<ExtraAddon>,
    /// Client id público de Trakt. El access token es el secreto `trakt`.
    pub trakt: TraktPrefs,
}

impl Default for Services {
    fn default() -> Self {
        Self {
            alldebrid: ServiceToggle::default(),
            realdebrid: ServiceToggle::default(),
            torbox: ServiceToggle::default(),
            debrid: DebridPrefs::default(),
            tmdb: ServiceToggle::default(),
            mediafusion_url: String::new(),
            aiostreams_url: String::new(),
            zilean_url: FACTORY_ZILEAN_URL.to_string(),
            newznab_url: String::new(),
            extra_stremio_addons: factory_addons(),
            trakt: TraktPrefs::default(),
        }
    }
}

/// Cuenta de Trakt para el scrobble y «seguir viendo». Vacía = no se sincroniza.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TraktPrefs {
    pub enabled: bool,
    pub client_id: String,
}

impl Default for TraktPrefs {
    fn default() -> Self {
        Self { enabled: false, client_id: String::new() }
    }
}

/// Addon Stremio que el usuario pega en Ajustes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ExtraAddon {
    pub name: String,
    pub url: String,
    pub enabled: bool,
}

impl Default for ExtraAddon {
    fn default() -> Self {
        Self { name: String::new(), url: String::new(), enabled: true }
    }
}

/// Quita `/manifest.json` (y la barra final) para poder pedir `/stream/…`.
pub fn normalize_stremio_base(url: &str) -> String {
    let mut text = url.trim().to_string();
    if let Some(query) = text.find(['?', '#']) {
        text.truncate(query);
    }
    let mut text = text.trim().trim_end_matches('/').to_string();
    let lower = text.to_ascii_lowercase();
    if let Some(index) = lower.rfind("/manifest.json") {
        text.truncate(index);
    }
    text.trim().trim_end_matches('/').to_string()
}

fn http_base(value: &str) -> String {
    let text = value.trim().trim_end_matches('/').to_string();
    if text.starts_with("http://") || text.starts_with("https://") {
        text
    } else {
        String::new()
    }
}

fn sanitize_addons(addons: impl Iterator<Item = ExtraAddon>) -> Vec<ExtraAddon> {
    let mut out = Vec::new();
    for mut addon in addons {
        addon.name = addon.name.trim().chars().take(40).collect();
        addon.url = http_base(&addon.url);
        if addon.url.is_empty() {
            continue;
        }
        if addon.name.is_empty() {
            addon.name = "Addon".into();
        }
        if out.len() >= 8 {
            break;
        }
        out.push(addon);
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DebridPrefs {
    /// Id del proveedor: `alldebrid`, `realdebrid` o `torbox`.
    pub active: String,
}

impl Default for DebridPrefs {
    fn default() -> Self {
        Self { active: "alldebrid".to_string() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ServiceToggle {
    pub enabled: bool,
}

impl Default for ServiceToggle {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PlayerPrefs {
    /// Decodificación por hardware: Media3/ExoPlayer prefiere los códecs de la GPU.
    pub hardware_decoding: bool,
    /// Memoria para el búfer de streaming (se traduce al `LoadControl` de Media3).
    pub cache_mib: u32,
    pub audio_lang: String,
    pub sub_lang: String,
    /// Al pulsar Reproducir, lanza la mejor fuente ES en caché (1080p/2160p).
    #[serde(default)]
    pub autoplay_best_es: bool,
    /// Techo de resolución del Modo Ahorro de Datos: `auto`, `1080p` o `720p`.
    #[serde(default)]
    pub max_playback_quality: String,
    /// Con `auto`, bajar solo cuando la conexión es de datos móviles.
    #[serde(default = "default_true")]
    pub auto_lower_on_cellular: bool,
}

fn default_true() -> bool {
    true
}

impl Default for PlayerPrefs {
    fn default() -> Self {
        Self {
            hardware_decoding: true,
            cache_mib: 128,
            audio_lang: DEFAULT_AUDIO_LANG.to_string(),
            sub_lang: DEFAULT_SUB_LANG.to_string(),
            autoplay_best_es: false,
            max_playback_quality: PLAYBACK_QUALITY_AUTO.to_string(),
            auto_lower_on_cellular: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogProfile {
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub enabled: bool,
}

impl Settings {
    /// Normaliza lo que llega del webview: nada de valores absurdos en disco.
    pub fn sanitize(&mut self) {
        // Un guardado del webview no debe rebajar la versión: eso volvería a
        // aplicar migraciones ya hechas en el siguiente arranque.
        self.version = SETTINGS_VERSION;
        self.nebula.sync_json_path = self.nebula.sync_json_path.trim().to_string();
        self.nebula.resolver_url = self.nebula.resolver_url.trim().to_string();
        self.player.cache_mib = self.player.cache_mib.clamp(CACHE_MIN_MIB, CACHE_MAX_MIB);
        self.player.audio_lang = clean_list(&self.player.audio_lang, DEFAULT_AUDIO_LANG);
        self.player.sub_lang = clean_list(&self.player.sub_lang, DEFAULT_SUB_LANG);
        // Techo de resolución: un valor desconocido vuelve a `auto` (sin límite).
        self.player.max_playback_quality = pick(
            &self.player.max_playback_quality,
            &PLAYBACK_QUALITIES,
            PLAYBACK_QUALITY_AUTO,
        );

        // Un proveedor desconocido en disco vuelve al valor por defecto.
        let active = self.services.debrid.active.trim().to_ascii_lowercase();
        self.services.debrid.active = if crate::debrid::Provider::from_id(&active).is_some() {
            active
        } else {
            DebridPrefs::default().active
        };
        self.services.mediafusion_url = http_base(&self.services.mediafusion_url);
        self.services.aiostreams_url = http_base(&self.services.aiostreams_url);
        self.services.zilean_url = http_base(&self.services.zilean_url);
        self.services.newznab_url = http_base(&self.services.newznab_url);
        self.services.trakt.client_id = self
            .services
            .trakt
            .client_id
            .trim()
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric())
            .take(80)
            .collect();
        // Antes de sanear: así el cupo de `sanitize_addons` no puede dejarlos
        // fuera, y un PeLis pegado a mano sin nombre recupera el suyo.
        self.ensure_factory_addons();
        self.services.extra_stremio_addons = sanitize_addons(self.services.extra_stremio_addons.drain(..));

        let mut seen = std::collections::HashSet::new();
        let mut catalogs = Vec::new();
        for profile in self.catalogs.drain(..) {
            let url = profile.url.trim().to_string();
            if url.is_empty() || !seen.insert(url.clone()) {
                continue;
            }
            catalogs.push(CatalogProfile {
                id: if profile.id.trim().is_empty() {
                    slug(&url)
                } else {
                    profile.id.trim().to_string()
                },
                label: profile.label.trim().to_string(),
                enabled: profile.enabled,
                url,
            });
            if catalogs.len() >= MAX_CATALOGS {
                break;
            }
        }

        // El catálogo de la app no se gestiona desde el webview: si un guardado
        // lo quitara (o el JSON llegara manipulado) se vuelve a poner. Va el
        // primero para que los orígenes del usuario, que se fusionan después,
        // tengan prioridad sobre él.
        if !DEFAULT_CATALOG_URL.is_empty() {
            if !catalogs.iter().any(|profile| profile.id == DEFAULT_CATALOG_ID) {
                catalogs.retain(|profile| profile.url != DEFAULT_CATALOG_URL);
                catalogs.insert(0, default_catalog());
            } else if let Some(builtin) = catalogs.iter_mut().find(|p| p.id == DEFAULT_CATALOG_ID) {
                *builtin = default_catalog();
            }
        }

        self.catalogs = catalogs;
    }
}

/// Ids de catálogos que estaban antes y ya no están (para borrar sus secretos).
pub fn removed_catalog_ids(old: &[CatalogProfile], new: &[CatalogProfile]) -> Vec<String> {
    let keep: std::collections::HashSet<&str> =
        new.iter().map(|profile| profile.id.as_str()).collect();
    old.iter()
        .filter(|profile| !keep.contains(profile.id.as_str()))
        .map(|profile| profile.id.clone())
        .collect()
}

fn clean_list(value: &str, fallback: &str) -> String {
    let cleaned: Vec<&str> = value
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if cleaned.is_empty() {
        fallback.to_string()
    } else {
        cleaned.join(",")
    }
}

/// Valor de una lista blanca, normalizado; cualquier otra cosa cae al defecto.
fn pick(value: &str, allowed: &[&str], fallback: &str) -> String {
    let clean = value.trim().to_ascii_lowercase();
    if allowed.contains(&clean.as_str()) {
        clean
    } else {
        fallback.to_string()
    }
}

fn slug(value: &str) -> String {
    let tail = value.rsplit('/').find(|part| !part.is_empty()).unwrap_or(value);
    let slug: String = tail
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(24)
        .collect::<String>()
        .to_ascii_lowercase();
    if slug.is_empty() {
        format!("cat{}", value.len())
    } else {
        slug
    }
}

pub fn path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|err| format!("no encuentro la carpeta de configuración: {err}"))?;
    std::fs::create_dir_all(&dir)
        .map_err(|err| format!("no pude crear «{}»: {err}", dir.display()))?;
    Ok(dir.join("settings.json"))
}

/// Carga los ajustes. Un JSON corrupto no rompe el arranque: se aparta y se
/// empieza con los valores por defecto.
pub fn load(app: &AppHandle) -> Settings {
    let Ok(file) = path(app) else {
        return Settings::default();
    };
    let Ok(text) = std::fs::read_to_string(&file) else {
        return Settings::default();
    };
    match serde_json::from_str::<Settings>(&text) {
        Ok(mut settings) => {
            settings.migrate();
            settings.ensure_factory_addons();
            settings.sanitize();
            settings
        }
        Err(_) => {
            let _ = std::fs::rename(&file, file.with_extension("json.invalid"));
            Settings::default()
        }
    }
}

pub fn save(app: &AppHandle, mut settings: Settings) -> Result<Settings, String> {
    settings.sanitize();
    let file = path(app)?;
    let text = serde_json::to_string_pretty(&settings)
        .map_err(|err| format!("no pude serializar los ajustes: {err}"))?;
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|err| format!("no pude escribir los ajustes: {err}"))?;
    std::fs::rename(&tmp, &file).map_err(|err| format!("no pude guardar los ajustes: {err}"))?;
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_ajustes_por_defecto_arrancan_con_bienvenida() {
        let settings = Settings::default();
        assert!(settings.first_run);
        assert!(settings.player.hardware_decoding);
        assert_eq!(settings.player.cache_mib, 128);
        assert_eq!(settings.version, SETTINGS_VERSION);
        assert!(settings.catalogs.is_empty());
    }

    #[test]
    fn la_migracion_rellena_el_catalogo_de_fabrica_si_no_hay_origenes() {
        let mut viejo: Settings =
            serde_json::from_str(r#"{ "version": 3, "firstRun": false, "catalogs": [] }"#).unwrap();
        viejo.migrate();
        assert!(viejo.catalogs.is_empty());

        // Con un origen propio no se toca nada, y una vez migrado no se repite
        // (así quitar el catálogo de fábrica es permanente).
        let mut propio: Settings = serde_json::from_str(
            r#"{ "version": 3, "catalogs": [{ "id": "mio", "url": "https://host/x.json", "enabled": true }] }"#,
        )
        .unwrap();
        propio.migrate();
        assert_eq!(propio.catalogs.len(), 1);
        assert_eq!(propio.catalogs[0].id, "mio");

        // v4 guardado sin orígenes (el móvil «sin fuentes») se repara una vez.
        let mut sin_fuentes: Settings =
            serde_json::from_str(r#"{ "version": 4, "catalogs": [] }"#).unwrap();
        sin_fuentes.migrate();
        assert!(sin_fuentes.catalogs.is_empty());

        // Ya en la versión actual, quitarlo del todo es respetado.
        let mut ya_migrado: Settings = serde_json::from_str(
            r#"{ "version": 7, "catalogs": [] }"#,
        )
        .unwrap();
        ya_migrado.migrate();
        assert!(ya_migrado.catalogs.is_empty());
    }

    #[test]
    fn solo_el_catalogo_de_fabrica_recibe_su_key() {
        assert!(!is_default_catalog(DEFAULT_CATALOG_URL));
        assert!(!is_default_catalog("https://otro.supabase.co/rest/v1/x"));
        assert!(!is_default_catalog("https://host/catalogo.json"));
    }

    #[test]
    fn un_json_parcial_hereda_los_valores_por_defecto() {
        let settings: Settings = serde_json::from_str(r#"{ "firstRun": false }"#).unwrap();
        assert!(!settings.first_run);
        assert!(settings.services.alldebrid.enabled);
        assert_eq!(settings.player.cache_mib, 128);
    }

    #[test]
    fn sanitize_acota_cache_y_descarta_catalogos_invalidos_o_repetidos() {
        let mut settings = Settings::default();
        settings.player.cache_mib = 99_999;
        settings.player.audio_lang = "  , ,".into();
        settings.catalogs = vec![
            CatalogProfile {
                id: String::new(),
                url: " https://host/mi-catalogo.json ".into(),
                label: "".into(),
                enabled: true,
            },
            CatalogProfile {
                id: "dup".into(),
                url: "https://host/mi-catalogo.json".into(),
                label: "".into(),
                enabled: false,
            },
            CatalogProfile {
                id: "vacio".into(),
                url: "   ".into(),
                label: "".into(),
                enabled: true,
            },
        ];
        settings.sanitize();

        assert_eq!(settings.player.cache_mib, CACHE_MAX_MIB);
        assert_eq!(settings.player.audio_lang, DEFAULT_AUDIO_LANG);
        assert_eq!(settings.catalogs.len(), 1);
        assert_eq!(settings.catalogs[0].id, "micatalogojson");
    }

    #[test]
    fn el_catalogo_integrado_no_se_puede_quitar_ni_reescribir() {
        let mut settings = Settings::default();
        settings.catalogs.clear();
        settings.sanitize();
        assert!(settings.catalogs.is_empty());

        settings.catalogs = vec![CatalogProfile {
            id: "mio".into(),
            url: "https://otro.example/x.json".into(),
            label: "Otro".into(),
            enabled: true,
        }];
        settings.sanitize();
        assert_eq!(settings.catalogs.len(), 1);
        assert_eq!(settings.catalogs[0].url, "https://otro.example/x.json");
    }

    #[test]
    fn el_proveedor_activo_desconocido_vuelve_a_alldebrid() {
        let mut settings = Settings::default();
        settings.services.debrid.active = "Premiumize".into();
        settings.sanitize();
        assert_eq!(settings.services.debrid.active, "alldebrid");

        settings.services.debrid.active = " TorBox ".into();
        settings.sanitize();
        assert_eq!(settings.services.debrid.active, "torbox");
    }

    #[test]
    fn detecta_los_catalogos_que_desaparecen() {
        let profile = |id: &str| CatalogProfile {
            id: id.into(),
            url: format!("https://host/{id}.json"),
            label: String::new(),
            enabled: true,
        };
        let old = vec![profile("uno"), profile("dos"), profile("tres")];
        let new = vec![profile("dos")];
        let mut removed = removed_catalog_ids(&old, &new);
        removed.sort();
        assert_eq!(removed, vec!["tres".to_string(), "uno".to_string()]);
        assert!(removed_catalog_ids(&new, &old).is_empty());
    }

    #[test]
    fn un_movil_recien_instalado_ya_busca_en_pelis() {
        let settings = Settings::default();
        assert!(FACTORY_PELIS_ADDON.is_empty());
        assert!(settings
            .services
            .extra_stremio_addons
            .iter()
            .any(|addon| addon.url == FACTORY_COMET_ADDON));
        assert!(!settings
            .services
            .extra_stremio_addons
            .iter()
            .any(|addon| addon.url.is_empty()));
    }

    /// Un addon de fábrica con la barra final y el nombre en blanco recupera su nombre.
    #[test]
    fn los_addons_de_fabrica_se_recuperan_en_cada_guardado() {
        let mut settings: Settings = serde_json::from_value(serde_json::json!({
            "version": 7,
            "services": {
                "extraStremioAddons": [
                    { "name": "", "url": format!("{}/", FACTORY_COMET_ADDON), "enabled": true }
                ]
            }
        }))
        .unwrap();
        settings.sanitize();
        let comet: Vec<&ExtraAddon> = settings
            .services
            .extra_stremio_addons
            .iter()
            .filter(|addon| addon.url.trim_end_matches('/') == FACTORY_COMET_ADDON.trim_end_matches('/'))
            .collect();
        assert_eq!(comet.len(), 1, "Comet no debe duplicarse");
        assert_eq!(comet[0].name, "Comet");
    }
}
