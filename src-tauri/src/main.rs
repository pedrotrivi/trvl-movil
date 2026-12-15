//! Binario de escritorio (solo para `tauri dev`/`tauri build` en el host de
//! desarrollo). En Android el arranque lo genera `tauri::mobile_entry_point`
//! desde `lib.rs`, así que este archivo no se compila para `aarch64-linux-android`.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    trvideos_lib::run();
}
