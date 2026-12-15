//! Puente al reproductor nativo **AndroidX Media3 / ExoPlayer**.
//!
//! La UI y el contrato de eventos no cambian (`player://tick`, `player://tracks`,
//! `player://error`): Rust habla con un plugin Kotlin (`Media3PlayerPlugin`) y
//! publica su estado en el webview. El vídeo se dibuja en una `PlayerView`
//! nativa **detrás** de la WebView (que se vuelve transparente), así el OSD de
//! React queda siempre encima y recibe los toques.
//!
//! El plugin solo existe en Android; en el host de desarrollo estas funciones
//! devuelven un error legible para que `cargo check` funcione igual.

use serde_json::Value;
use tauri::AppHandle;

pub const NOT_READY: &str = "El reproductor Media3 solo está disponible en Android";

// ---------------------------------------------------------------------------
// Host de desarrollo (Windows/Linux/macOS): sin plugin nativo
// ---------------------------------------------------------------------------

#[cfg(not(target_os = "android"))]
pub fn init<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("media3").build()
}

#[cfg(not(target_os = "android"))]
pub fn call(_app: &AppHandle, _command: &str, _payload: Value) -> Result<Value, String> {
    Err(NOT_READY.into())
}

#[cfg(not(target_os = "android"))]
pub async fn call_async(_app: &AppHandle, _command: &str, _payload: Value) -> Result<Value, String> {
    Err(NOT_READY.into())
}

#[cfg(not(target_os = "android"))]
pub async fn stop_async(_app: &AppHandle) {}

#[cfg(not(target_os = "android"))]
pub fn start_polling(_app: &AppHandle) {}

#[cfg(not(target_os = "android"))]
pub fn stop(_app: &AppHandle) {}

// ---------------------------------------------------------------------------
// Android
// ---------------------------------------------------------------------------

#[cfg(target_os = "android")]
mod android {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::Duration;
    use tauri::plugin::{Builder, PluginHandle, TauriPlugin};
    use tauri::{Emitter, Manager, Runtime, Wry};

    /// Cada cuánto se pregunta el estado al reproductor nativo.
    const TICK: Duration = Duration::from_millis(250);

    pub struct Media3State<R: Runtime> {
        handle: Mutex<Option<PluginHandle<R>>>,
        /// Cada `load` la sube y los hilos de ticks de sesiones anteriores se
        /// retiran solos (evita dos publicadores a la vez).
        generation: Arc<AtomicU64>,
        poller: Mutex<Option<JoinHandle<()>>>,
    }

    impl<R: Runtime> Media3State<R> {
        fn new(handle: Option<PluginHandle<R>>) -> Self {
            Self {
                handle: Mutex::new(handle),
                generation: Arc::new(AtomicU64::new(0)),
                poller: Mutex::new(None),
            }
        }

        /// Copia del asa: `run_mobile_plugin` bloquea, así que nunca se llama
        /// con el candado tomado.
        fn handle(&self) -> Option<PluginHandle<R>> {
            self.handle.lock().ok().and_then(|slot| slot.clone())
        }

        fn call(&self, command: &str, payload: Value) -> Result<Value, String> {
            let handle = self.handle().ok_or_else(|| NOT_READY.to_string())?;
            handle
                .run_mobile_plugin::<Value>(command, payload)
                .map_err(|err| err.to_string())
        }
    }

    pub fn init<R: Runtime>() -> TauriPlugin<R> {
        Builder::new("media3")
            .setup(|app, api| {
                // Un fallo al registrar el plugin no debe impedir arrancar la
                // app: la reproducción avisará con un error legible.
                match api.register_android_plugin("com.nebula", "Media3PlayerPlugin") {
                    Ok(handle) => {
                        app.manage(Media3State::new(Some(handle)));
                    }
                    Err(err) => {
                        eprintln!("media3: no pude registrar el plugin Android: {err}");
                        app.manage(Media3State::<R>::new(None));
                    }
                }
                Ok(())
            })
            .build()
    }

    fn state(app: &AppHandle) -> Result<tauri::State<'_, Media3State<Wry>>, String> {
        app.try_state::<Media3State<Wry>>()
            .ok_or_else(|| NOT_READY.to_string())
    }

    pub fn call(app: &AppHandle, command: &str, payload: Value) -> Result<Value, String> {
        state(app)?.call(command, payload)
    }

    /// Igual que [`call`] pero sin bloquear el hilo: el plugin responde desde el
    /// hilo de UI, así que llamar en modo bloqueante desde el hilo principal
    /// dejaría la app colgada. Desde los comandos `async` esto es lo correcto.
    pub async fn call_async(app: &AppHandle, command: &str, payload: Value) -> Result<Value, String> {
        let handle = {
            let state = state(app)?;
            state.handle()
        }
        .ok_or_else(|| NOT_READY.to_string())?;
        handle
            .run_mobile_plugin_async::<Value>(command, payload)
            .await
            .map_err(|err| err.to_string())
    }

    pub fn stop(app: &AppHandle) {
        if let Ok(state) = state(app) {
            // Invalida el hilo de ticks aunque el `stop` de Kotlin falle.
            state.generation.fetch_add(1, Ordering::SeqCst);
        }
        // Liberar el códec y quitar la vista: el próximo load crea otro.
        let _ = call(app, "stop", json!({}));
    }

    pub async fn stop_async(app: &AppHandle) {
        if let Ok(state) = state(app) {
            state.generation.fetch_add(1, Ordering::SeqCst);
        }
        let _ = call_async(app, "stop", json!({})).await;
    }

    /// Arranca el hilo que publica los ticks de esta sesión.
    pub fn start_polling(app: &AppHandle) {
        let Ok(state) = state(app) else { return };
        let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let Ok(mut slot) = state.poller.lock() else { return };
        let app = app.clone();
        *slot = Some(std::thread::spawn(move || poll_loop(app, generation)));
    }

    fn poll_loop(app: AppHandle, generation: u64) {
        let mut last_tracks = String::new();
        let mut last_error = String::new();
        let mut failures = 0u32;
        loop {
            let Some(state) = app.try_state::<Media3State<Wry>>() else {
                return;
            };
            if state.generation.load(Ordering::SeqCst) != generation {
                break;
            }
            // El `State` es un préstamo: se suelta antes de dormir el hilo.
            let answer = state.call("poll", json!({}));
            drop(state);

            match answer {
                Ok(value) => {
                    failures = 0;
                    if value.get("active").and_then(Value::as_bool) == Some(false) {
                        break;
                    }
                    if let Some(tick) = value.get("tick") {
                        if let Some(seconds) = tick.get("timePos").and_then(|value| value.as_f64()) {
                            if seconds.is_finite() && seconds >= 0.0 {
                                crate::note_playback_progress(&app, (seconds * 1000.0) as u64);
                            }
                        }
                        let _ = app.emit("player://tick", tick.clone());
                    }
                    if let Some(tracks) = value.get("tracks") {
                        let encoded = tracks.to_string();
                        if encoded != last_tracks {
                            last_tracks = encoded;
                            let _ = app.emit("player://tracks", tracks.clone());
                        }
                    }
                    if let Some(message) = value.get("error").and_then(Value::as_str) {
                        let message = message.trim();
                        // El mismo error se repite en cada tick: se avisa una vez.
                        if message.is_empty() {
                            last_error.clear();
                        } else if message != last_error {
                            last_error = message.to_string();
                            let _ = app.emit("player://error", message.to_string());
                        }
                    }
                }
                // Un fallo puntual de JNI no debe congelar el OSD; veinte
                // seguidos sí indican que el plugin ya no está.
                Err(_) => {
                    failures += 1;
                    if failures >= 20 {
                        break;
                    }
                }
            }
            std::thread::sleep(TICK);
        }
    }
}

#[cfg(target_os = "android")]
pub use android::{call, call_async, init, start_polling, stop, stop_async};
