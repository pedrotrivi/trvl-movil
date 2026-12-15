//! Secretos en el almacenamiento privado de la app.
//!
//! Cada dispositivo guarda sus propias cuentas: el instalador no lleva ninguna
//! clave y nada de aquí viaja a otros equipos. El webview nunca recibe el valor
//! en claro, solo `secret_status` con la máscara.
//!
//! ## Dónde viven (Android)
//!
//! Los valores se guardan en `app_data_dir()/secrets.json`, que en Android es
//! `/data/data/com.nebula/files/secrets.json`: un directorio privado
//! que solo esta app puede leer (ni el usuario ni otras apps tienen acceso).
//!
//! > En la **Fase 3** este módulo se sustituye por el puente hacia
//! > `EncryptedSharedPreferences` de Android (respaldado por Android Keystore),
//! > que añade cifrado en reposo. La interfaz (`get`/`set`/`clear`/`masked` y
//! > los ids de catálogo) se mantiene idéntica, así que el resto del backend no
//! > cambia.
//!
//! En builds de desarrollo, si el almacén no tiene nada, se consulta el `.env`
//! como atajo. En release `env_config::load` devuelve vacío.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

pub const TMDB: &str = "tmdb";

/// Id del secreto con la `apikey` de un catálogo privado (Supabase).
pub fn catalog_apikey_id(profile_id: &str) -> String {
    format!("catalog:{}:apikey", profile_id.trim())
}

/// Id del secreto con el `Authorization: Bearer` de un catálogo privado.
pub fn catalog_token_id(profile_id: &str) -> String {
    format!("catalog:{}:token", profile_id.trim())
}

#[derive(Default, Serialize, Deserialize)]
struct SecretStore {
    values: BTreeMap<String, String>,
}

fn file(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("no encuentro la carpeta de datos: {err}"))?;
    std::fs::create_dir_all(&dir)
        .map_err(|err| format!("no pude crear «{}»: {err}", dir.display()))?;
    Ok(dir.join("secrets.json"))
}

fn read(app: &AppHandle) -> SecretStore {
    let Ok(path) = file(app) else {
        return SecretStore::default();
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return SecretStore::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

fn write(app: &AppHandle, store: &SecretStore) -> Result<(), String> {
    let path = file(app)?;
    let text = serde_json::to_string_pretty(store)
        .map_err(|err| format!("no pude serializar los secretos: {err}"))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|err| format!("no pude escribir los secretos: {err}"))?;
    std::fs::rename(&tmp, &path).map_err(|err| format!("no pude guardar los secretos: {err}"))?;
    Ok(())
}

/// Lee un secreto guardado por este usuario del dispositivo, si existe.
pub fn get(app: &AppHandle, id: &str) -> Option<String> {
    let store = read(app);
    store
        .values
        .get(id)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// Guarda (o sustituye) el secreto. Un valor vacío equivale a borrarlo.
pub fn set(app: &AppHandle, id: &str, value: &str) -> Result<(), String> {
    let value = value.trim();
    if value.is_empty() {
        return clear(app, id);
    }
    let mut store = read(app);
    store.values.insert(id.to_string(), value.to_string());
    write(app, &store)
}

pub fn clear(app: &AppHandle, id: &str) -> Result<(), String> {
    let mut store = read(app);
    if store.values.remove(id).is_none() {
        return Ok(());
    }
    write(app, &store)
}

/// Últimos 4 caracteres, para que el usuario reconozca la clave sin verla.
pub fn masked(app: &AppHandle, id: &str) -> Option<String> {
    let value = get(app, id)?;
    let chars: Vec<char> = value.chars().collect();
    let tail: String = chars[chars.len().saturating_sub(4)..].iter().collect();
    Some(format!("••••{tail}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_secretos_de_catalogo_se_derivan_del_perfil() {
        assert_eq!(catalog_apikey_id("micatalogo"), "catalog:micatalogo:apikey");
        assert_eq!(catalog_token_id(" micatalogo "), "catalog:micatalogo:token");
        // Dos perfiles distintos no comparten secretos.
        assert_ne!(catalog_token_id("a"), catalog_token_id("b"));
    }
}
