import { create } from "zustand";
import { syncDataSaver } from "../lib/dataSaver";
import type { QualityChoice } from "../lib/quality";
import { tauriAvailable } from "../lib/tauri";
import {
  playerLoad,
  playerLoadMagnet,
  playerSeek,
  playerSetAudioTrack,
  playerSetMute,
  playerSetResize,
  playerSetSpeed,
  playerSetSubDelay,
  playerSetSubtitleTrack,
  playerSetVolume,
  playerTogglePause,
  type MediaTrack,
  type PlayerTick,
  type TrackKind,
} from "../lib/playerBridge";
import { detectLinkKind, isHttpUrl, resolveDebridLink } from "../services/debrid";
import { isNebulaRef, resolveNebulaUri } from "../services/nebula";

export { tauriAvailable };
export type { MediaTrack, PlayerTick, TrackKind };

/** Aspectos de una pista que se conservan al cambiar de resolución. */
export interface TrackPreference {
  lang: string;
  codec: string;
}

export interface PendingTracks {
  audio: TrackPreference | null;
  sub: TrackPreference | null;
}

export interface PlayerStats {
  fps: number;
  droppedFrames: number;
  cacheSeconds: number;
  hwdec: string;
}

interface PlayerState {
  source: string;
  paused: boolean;
  timePos: number;
  duration: number;
  bufferPercent: number;
  audioTracks: MediaTrack[];
  subtitleTracks: MediaTrack[];
  stats: PlayerStats;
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
  /** `fit` deja barras; `zoom` llena la pantalla recortando los bordes. */
  resizeMode: "fit" | "zoom";
  pendingSeek: number | null;
  /** 0..1 cuando Trakt no trae el segundo, solo el porcentaje. */
  pendingRatio: number | null;
  ended: boolean;
  trackMenuOpen: boolean;
  statsOpen: boolean;
  speedMenuOpen: boolean;
  inputOpen: boolean;
  /** Mejores fuentes por resolución del título/episodio en curso. */
  alternatives: QualityChoice[];
  /** Episodio al que pertenecen `alternatives` (ver `qualityKey`). */
  alternativesKey: string | null;
  qualityMenuOpen: boolean;
  /** Pistas que hay que recuperar cuando lleguen las del vídeo nuevo. */
  pendingTracks: PendingTracks | null;
  error: string | null;
  status: string | null;
  busy: boolean;
  setSource: (source: string) => void;
  clearSource: () => void;
  setTrackMenuOpen: (open: boolean) => void;
  setStatsOpen: (open: boolean) => void;
  setSpeedMenuOpen: (open: boolean) => void;
  setInputOpen: (open: boolean) => void;
  setAlternatives: (alternatives: QualityChoice[], key?: string) => void;
  setQualityMenuOpen: (open: boolean) => void;
  setPendingTracks: (pending: PendingTracks | null) => void;
  closePanels: () => void;
  applyTick: (tick: PlayerTick) => void;
  applyTracks: (tracks: MediaTrack[]) => void;
  setVolume: (volume: number) => void;
  setMuted: (muted: boolean) => void;
  setSpeed: (speed: number) => void;
  setSubDelay: (delay: number) => void;
  setResizeMode: (mode: "fit" | "zoom") => void;
  setError: (error: string | null) => void;
  setStatus: (status: string | null) => void;
  setBusy: (busy: boolean) => void;
}

const emptyStats: PlayerStats = {
  fps: 0,
  droppedFrames: 0,
  cacheSeconds: 0,
  hwdec: "",
};

export const clamp = (value: number, min: number, max: number) => Math.min(max, Math.max(min, value));

/**
 * Tras mover un control a mano, ignoramos ese valor del poller unos ms para que
 * el slider no "salte atrás" mientras Media3 procesa el cambio.
 */
const holdUntil: Record<string, number> = { volume: 0, time: 0, subDelay: 0, speed: 0 };
function hold(key: keyof typeof holdUntil, ms = 800) {
  holdUntil[key] = Date.now() + ms;
}
function held(key: keyof typeof holdUntil) {
  return Date.now() < holdUntil[key];
}

/** Preferencia de encaje del vídeo, recordada entre sesiones. */
const RESIZE_KEY = "trvideos:resize";
function storedResize(): "fit" | "zoom" {
  try {
    return localStorage.getItem(RESIZE_KEY) === "zoom" ? "zoom" : "fit";
  } catch {
    return "fit";
  }
}

export const usePlayerStore = create<PlayerState>((set) => ({
  source: "",
  paused: true,
  timePos: 0,
  duration: 0,
  bufferPercent: 0,
  audioTracks: [],
  subtitleTracks: [],
  stats: emptyStats,
  volume: 100,
  muted: false,
  speed: 1,
  subDelay: 0,
  filename: "",
  mediaTitle: "",
  videoHeight: 0,
  videoGamma: "",
  audioCodec: "",
  audioLang: "",
  audioChannels: "",
  subtitleLang: "",
  resizeMode: storedResize(),
  pendingSeek: null,
  pendingRatio: null,
  ended: false,
  trackMenuOpen: false,
  statsOpen: false,
  speedMenuOpen: false,
  inputOpen: false,
  alternatives: [],
  alternativesKey: null,
  qualityMenuOpen: false,
  pendingTracks: null,
  error: null,
  status: null,
  busy: false,
  setSource: (source) => set({ source }),
  clearSource: () =>
    set({
      source: "",
      filename: "",
      mediaTitle: "",
      timePos: 0,
      duration: 0,
      bufferPercent: 0,
      paused: true,
      audioTracks: [],
      subtitleTracks: [],
      videoHeight: 0,
      videoGamma: "",
      audioCodec: "",
      audioLang: "",
      audioChannels: "",
      subtitleLang: "",
      stats: emptyStats,
      status: null,
      error: null,
      pendingSeek: null,
  pendingRatio: null,
  ended: false,
      inputOpen: false,
      qualityMenuOpen: false,
    }),
  setTrackMenuOpen: (trackMenuOpen) => set({ trackMenuOpen }),
  setStatsOpen: (statsOpen) => set({ statsOpen }),
  setSpeedMenuOpen: (speedMenuOpen) => set({ speedMenuOpen }),
  setInputOpen: (inputOpen) => set({ inputOpen }),
  setAlternatives: (alternatives, key) =>
    set({ alternatives, alternativesKey: key ?? null }),
  setQualityMenuOpen: (qualityMenuOpen) => set({ qualityMenuOpen }),
  // `pendingTracks` no se limpia aquí a propósito: el cambio de calidad lo
  // escribe justo antes de cargar el vídeo nuevo y `applyTracks` lo consume.
  setPendingTracks: (pendingTracks) => set({ pendingTracks }),
  closePanels: () =>
    set({
      trackMenuOpen: false,
      statsOpen: false,
      speedMenuOpen: false,
      qualityMenuOpen: false,
    }),
  applyTick: (tick) => {
    set((state) => ({
      timePos: held("time") ? state.timePos : tick.timePos,
      duration: tick.duration,
      paused: tick.paused,
      bufferPercent: tick.bufferPercent,
      // Los avisos de "ya está listo / reproduciendo" solo tienen sentido hasta
      // que hay imagen: en cuanto el vídeo avanza se quitan para que no queden
      // flotando sobre la película.
      status:
        tick.duration > 0 && tick.timePos > 0.5 && isReadyNotice(state.status)
          ? null
          : state.status,
      stats: {
        fps: tick.fps,
        droppedFrames: tick.droppedFrames,
        cacheSeconds: tick.cacheSeconds,
        hwdec: tick.hwdec,
      },
      volume: held("volume") ? state.volume : tick.volume,
      muted: tick.muted,
      speed: held("speed") ? state.speed : tick.speed,
      subDelay: held("subDelay") ? state.subDelay : tick.subDelay,
      resizeMode: tick.resizeMode ? (tick.resizeMode === "zoom" ? "zoom" : "fit") : state.resizeMode,
      filename: tick.filename || state.filename,
      mediaTitle: tick.mediaTitle || state.mediaTitle,
      videoHeight: tick.videoHeight,
      videoGamma: tick.videoGamma,
      audioCodec: tick.audioCodec,
      audioLang: tick.audioLang,
      audioChannels: tick.audioChannels,
      subtitleLang: tick.subtitleLang,
      ended: Boolean(tick.ended) || (tick.duration > 30 && tick.timePos >= tick.duration - 0.6),
    }));

    // Reanudar "continuar viendo": esperamos a que Media3 conozca la duración.
    const pendingSeek = usePlayerStore.getState().pendingSeek;
    const pendingRatio = usePlayerStore.getState().pendingRatio;
    if (pendingSeek != null && tick.duration > 0) {
      usePlayerStore.setState({ pendingSeek: null });
      void seekTo(pendingSeek);
    } else if (pendingRatio != null && tick.duration > 0) {
      usePlayerStore.setState({ pendingRatio: null });
      void seekTo(pendingRatio * tick.duration);
    }
  },
  applyTracks: (tracks) => {
    const audio = tracks.filter((track) => track.kind === "audio");
    const subs = tracks.filter((track) => track.kind === "sub");
    set({ audioTracks: audio, subtitleTracks: subs });

    // Tras un cambio de calidad las pistas son otras: se recupera el idioma
    // (y el códec si se puede) que el usuario tenía elegido antes.
    const pending = usePlayerStore.getState().pendingTracks;
    if (!pending) return;
    usePlayerStore.setState({ pendingTracks: null });
    if (pending.audio) {
      const hit = matchTrack(audio, pending.audio);
      if (hit) void selectTrack("audio", hit.id);
    }
    if (pending.sub) {
      const hit = matchTrack(subs, pending.sub);
      if (hit) void selectTrack("sub", hit.id);
    }
  },
  setVolume: (volume) => set({ volume }),
  setMuted: (muted) => set({ muted }),
  setSpeed: (speed) => set({ speed }),
  setSubDelay: (subDelay) => set({ subDelay }),
  setResizeMode: (resizeMode) => {
    try {
      localStorage.setItem(RESIZE_KEY, resizeMode);
    } catch {
      /* sin almacenamiento: solo afecta a esta sesión */
    }
    set({ resizeMode });
  },
  setError: (error) => set({ error }),
  setStatus: (status) => set({ status }),
  setBusy: (busy) => set({ busy }),
}));

function message(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  return "falló la llamada al reproductor";
}

/**
 * Pista equivalente a la que sonaba antes de cambiar de resolución: mismo
 * idioma (y mismo códec si el release nuevo también lo trae).
 */
function matchTrack(tracks: MediaTrack[], preference: TrackPreference): MediaTrack | null {
  if (tracks.length === 0) return null;
  const lang = preference.lang.trim().toLowerCase();
  const sameLang = lang ? tracks.filter((track) => track.lang.trim().toLowerCase() === lang) : [];
  const pool = sameLang.length > 0 ? sameLang : tracks;
  const codec = preference.codec.trim().toLowerCase();
  return (
    (codec ? pool.find((track) => track.codec.trim().toLowerCase() === codec) : undefined) ??
    pool[0] ??
    null
  );
}

let statusTimer: ReturnType<typeof setTimeout> | null = null;

/** Avisos que ya no aportan nada cuando hay imagen en movimiento. */
const isReadyNotice = (status: string | null): boolean =>
  status !== null &&
  (status.startsWith("Debrid Instant") ||
    status.startsWith("Reproduciendo") ||
    status.startsWith("AllDebrid"));

/**
 * Aviso efímero sobre el vídeo. `setStatus` deja el texto fijo hasta el
 * siguiente cambio; los mensajes informativos deben desaparecer solos.
 */
export function flashStatus(text: string, ms = 6000): void {
  usePlayerStore.getState().setStatus(text);
  if (statusTimer !== null) clearTimeout(statusTimer);
  statusTimer = setTimeout(() => {
    statusTimer = null;
    const state = usePlayerStore.getState();
    if (state.status === text) state.setStatus(null);
  }, ms);
}

export function isMagnet(value: string): boolean {
  return value.trim().toLowerCase().startsWith("magnet:");
}

export interface LoadOptions {
  /** Título limpio para el OSD (el catálogo lo conoce; Media3 no). */
  title?: string;
  /** Episodio pedido: dentro de un pack de temporada elige ese capítulo. */
  season?: number;
  episode?: number;
  /** Si falla, ¿reabrir el diálogo de origen? Solo en el flujo manual. */
  openDialogOnError?: boolean;
  /** No cerrar el diálogo al empezar: el flujo manual lo cierra al reproducir. */
  keepDialogOpen?: boolean;
}

/** Carga una URL o magnet. Devuelve `true` si Media3 aceptó el contenido. */
export async function loadSource(url: string, options: LoadOptions = {}): Promise<boolean> {
  const { title, season, episode, openDialogOnError = true, keepDialogOpen = false } = options;
  const trimmed = url.trim();
  const store = usePlayerStore.getState();
  store.setSource(trimmed);
  store.setError(null);
  store.setStatus(null);
  // Modo Ahorro de Datos: Media3 usa un búfer más corto antes de abrir el vídeo.
  await syncDataSaver();
  if (!keepDialogOpen) store.setInputOpen(false);
  store.closePanels();

  if (isNebulaRef(trimmed)) {
    store.setBusy(true);
    store.setStatus("Resolviendo enlace Nebula…");
    let direct = "";
    try {
      direct = (await resolveNebulaUri(trimmed)).url;
    } catch (error) {
      store.setStatus(null);
      store.setError(message(error));
      store.setBusy(false);
      if (openDialogOnError) store.setInputOpen(true);
      return false;
    }
    store.setBusy(false);
    return loadSource(direct, options);
  }

  // El encaje elegido (Ajustar / Rellenar) se conserva entre vídeos: se vuelve a
  // aplicar antes de cargar, porque el PlayerView se crea de cero cada vez.
  try {
    await playerSetResize(usePlayerStore.getState().resizeMode);
  } catch {
    /* el plugin decide si puede aplicarlo */
  }

  if (isMagnet(trimmed)) {
    store.setBusy(true);
    store.setStatus("Resolviendo magnet…");
    try {
      await playerLoadMagnet(trimmed, title ?? null, season, episode);
      return true;
    } catch (error) {
      store.setStatus(null);
      store.setError(message(error));
      if (openDialogOnError) store.setInputOpen(true);
      return false;
    } finally {
      store.setBusy(false);
    }
  }

  // Enlaces de hoster: se desbloquean en Rust con el proveedor Debrid activo
  // y se reproduce la URL directa.
  if (isHttpUrl(trimmed)) {
    const probe = await detectLinkKind(trimmed);
    const hoster = probe.kind === "hoster";
    if (!hoster) {
      store.setBusy(true);
      try {
        await playerLoad(trimmed, title ?? null);
        return true;
      } catch (error) {
        store.setStatus(null);
        store.setError(message(error));
        if (openDialogOnError) store.setInputOpen(true);
        return false;
      } finally {
        store.setBusy(false);
      }
    }

    store.setBusy(true);
    store.setStatus("Desbloqueando enlace del hoster…");
    try {
      const resolved = await resolveDebridLink(trimmed);
      if (resolved.resolved && resolved.url) {
        await playerLoad(resolved.url, title ?? resolved.filename ?? null);
        return true;
      }
      throw new Error(
        resolved.note ??
          "No pude desbloquear el enlace del hoster: conecta AllDebrid, Real-Debrid o TorBox en Ajustes → Servicios.",
      );
    } catch (error) {
      store.setStatus(null);
      store.setError(message(error));
      if (openDialogOnError) store.setInputOpen(true);
      return false;
    } finally {
      store.setBusy(false);
    }
  }

  store.setBusy(true);
  try {
    await playerLoad(trimmed, title ?? null);
    return true;
  } catch (error) {
    store.setStatus(null);
    store.setError(message(error));
    if (openDialogOnError) store.setInputOpen(true);
    return false;
  } finally {
    store.setBusy(false);
  }
}

export async function togglePause() {
  const { paused, duration } = usePlayerStore.getState();
  // Todavía no hay vídeo (resolviendo el hoster o cargando): no se toca el
  // icono, que se quedaría al revés sin nada que pausar.
  if (duration === 0) {
    try {
      await playerTogglePause();
    } catch {
      /* aún sin reproductor: se ignora */
    }
    return;
  }
  usePlayerStore.setState({ paused: !paused });
  try {
    await playerTogglePause();
  } catch (error) {
    usePlayerStore.setState({ paused, error: message(error) });
  }
}

export async function seekTo(seconds: number) {
  const { duration } = usePlayerStore.getState();
  // Sin duración conocida el vídeo todavía no está cargado: un salto ahora
  // solo serviría para marcar una posición falsa en el OSD.
  if (duration <= 0) return;
  const target = clamp(seconds, 0, duration);
  hold("time", 500);
  usePlayerStore.setState({ timePos: target });
  try {
    await playerSeek(target);
  } catch (error) {
    usePlayerStore.getState().setError(message(error));
  }
}

export async function seekBy(delta: number) {
  const { timePos } = usePlayerStore.getState();
  await seekTo(timePos + delta);
}

/** Cambia el encaje del vídeo (`fit` con barras / `zoom` a pantalla completa). */
export async function setResizeMode(mode: "fit" | "zoom") {
  usePlayerStore.getState().setResizeMode(mode);
  if (!tauriAvailable()) return;
  try {
    await playerSetResize(mode);
  } catch (error) {
    usePlayerStore.getState().setError(message(error));
  }
}

export async function toggleResize() {
  const current = usePlayerStore.getState().resizeMode;
  await setResizeMode(current === "zoom" ? "fit" : "zoom");
}

export async function selectTrack(kind: TrackKind, id: number) {
  const previousAudio = usePlayerStore.getState().audioTracks;
  const previousSubs = usePlayerStore.getState().subtitleTracks;
  if (kind === "audio") {
    usePlayerStore.setState({
      audioTracks: previousAudio.map((track) => ({ ...track, selected: track.id === id })),
    });
  } else {
    usePlayerStore.setState({
      subtitleTracks: previousSubs.map((track) => ({
        ...track,
        selected: id >= 0 && track.id === id,
      })),
    });
  }
  try {
    if (kind === "audio") await playerSetAudioTrack(id);
    else await playerSetSubtitleTrack(id);
  } catch (error) {
    usePlayerStore.setState({
      audioTracks: previousAudio,
      subtitleTracks: previousSubs,
      error: message(error),
    });
  }
}

export async function changeVolume(value: number) {
  const next = clamp(value, 0, 150);
  const store = usePlayerStore.getState();
  hold("volume");
  store.setVolume(next);
  if (next > 0 && store.muted) {
    store.setMuted(false);
    try {
      await playerSetMute(false);
    } catch {
      /* el siguiente tick corrige el estado */
    }
  }
  try {
    await playerSetVolume(next);
  } catch (error) {
    usePlayerStore.getState().setError(message(error));
  }
}

export async function nudgeVolume(delta: number) {
  await changeVolume(usePlayerStore.getState().volume + delta);
}

export async function toggleMute() {
  const next = !usePlayerStore.getState().muted;
  usePlayerStore.setState({ muted: next });
  try {
    await playerSetMute(next);
  } catch (error) {
    usePlayerStore.setState({ muted: !next, error: message(error) });
  }
}

export async function changeSpeed(value: number) {
  const next = clamp(value, 0.25, 4);
  hold("speed");
  usePlayerStore.setState({ speed: next, speedMenuOpen: false });
  try {
    await playerSetSpeed(next);
  } catch (error) {
    usePlayerStore.getState().setError(message(error));
  }
}

export async function changeSubDelay(value: number) {
  const next = clamp(Math.round(value * 10) / 10, -30, 30);
  hold("subDelay");
  usePlayerStore.setState({ subDelay: next });
  try {
    await playerSetSubDelay(next);
  } catch (error) {
    usePlayerStore.getState().setError(message(error));
  }
}
