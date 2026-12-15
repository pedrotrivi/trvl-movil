/**
 * Puente hacia el reproductor nativo AndroidX Media3 / ExoPlayer.
 *
 * Esta es la **única frontera** entre la UI y el motor de reproducción. Todos
 * los comandos y eventos están fijados aquí (y en `src-tauri/src/player_bridge.rs`)
 * para que el plugin Kotlin de Media3 se conecte en la Fase 3 sin tocar el resto
 * del frontend. El backend Rust traduce cada llamada a la API de Media3:
 *
 * - `player_load`          → `exoPlayer.setMediaItem(MediaItem.fromUri(url))`
 * - `player_load_magnet`   → resuelve el magnet con Debrid y luego `player_load`
 * - `player_toggle_pause`  → `exoPlayer.play()` / `pause()`
 * - `player_seek`          → `exoPlayer.seekTo(seconds * 1000)`
 * - `player_set_audio_track` / `player_set_subtitle_track` → `trackSelector`
 * - `player_set_volume` / `player_set_mute` → `exoPlayer.volume` / device volume
 * - `player_set_speed`     → `PlaybackParameters(speed)`
 * - `player_set_sub_delay` → offset de subtítulos
 *
 * Eventos (escuchados en `App.tsx`):
 * - `player://tick`   → `PlayerTick` (posición, duración, búfer, códecs…)
 * - `player://tracks` → `MediaTrack[]` (pistas de audio y subtítulos)
 * - `player://error` / `player://status` → `string`
 */

import { invoke } from "@tauri-apps/api/core";

export type TrackKind = "audio" | "sub";

export interface MediaTrack {
  id: number;
  kind: TrackKind;
  codec: string;
  lang: string;
  title: string;
  selected: boolean;
  channels: number;
  forced: boolean;
  isDefault: boolean;
}

export interface PlayerTick {
  timePos: number;
  duration: number;
  paused: boolean;
  bufferPercent: number;
  fps: number;
  droppedFrames: number;
  cacheSeconds: number;
  hwdec: string;
  volume: number;
  muted: boolean;
  speed: number;
  subDelay: number;
  filename: string;
  mediaTitle: string;
  videoHeight: number;
  videoGamma: string;
  audioCodec: string;
  audioLang: string;
  audioChannels: string;
  subtitleLang: string;
  /** Encaje del vídeo: `fit` (barras) o `zoom` (llena la pantalla recortando). */
  resizeMode: string;
  /** Media3 llegó a `STATE_ENDED`. */
  ended?: boolean;
}

// ---------------------------------------------------------------------------
// Comandos (frontend → backend → Media3)
// ---------------------------------------------------------------------------

export function playerLoad(url: string, title: string | null): Promise<void> {
  return invoke("player_load", { url, title });
}

export function playerLoadMagnet(
  magnet: string,
  title: string | null,
  season?: number,
  episode?: number,
): Promise<string> {
  return invoke("player_load_magnet", { magnet, title, season: season ?? null, episode: episode ?? null });
}

export function playerStop(): Promise<void> {
  return invoke("player_stop");
}

export function playerTogglePause(): Promise<void> {
  return invoke("player_toggle_pause");
}

export function playerSeek(seconds: number): Promise<void> {
  return invoke("player_seek", { seconds });
}

export function playerSetAudioTrack(id: number): Promise<void> {
  return invoke("player_set_audio_track", { id });
}

export function playerSetSubtitleTrack(id: number): Promise<void> {
  return invoke("player_set_subtitle_track", { id });
}

export function playerSetVolume(volume: number): Promise<void> {
  return invoke("player_set_volume", { volume });
}

export function playerSetMute(muted: boolean): Promise<void> {
  return invoke("player_set_mute", { muted });
}

export function playerSetSpeed(speed: number): Promise<void> {
  return invoke("player_set_speed", { speed });
}

export function playerSetSubDelay(delay: number): Promise<void> {
  return invoke("player_set_sub_delay", { delay });
}

export function playerSetResize(mode: string): Promise<void> {
  return invoke("player_set_resize", { mode });
}
