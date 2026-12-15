import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useEffect, useRef } from "react";
import { HomeView } from "./components/HomeView";
import { DebridCloudPanel } from "./components/DebridCloudPanel";
import { Onboarding } from "./components/Onboarding";
import { PlayerOSD } from "./components/PlayerOSD";
import { SettingsPanel } from "./components/settings/SettingsPanel";
import { SourceDialog } from "./components/SourceDialog";
import { Splash } from "./components/Splash";
import { usePlaybackSession } from "./hooks/usePlaybackSession";
import { useIdleHide } from "./hooks/useIdleHide";
import { registerNetworkPrefs } from "./lib/dataSaver";
import { refreshNetworkState } from "./lib/quality";
import { useCatalogStore } from "./store/catalogStore";
import { useSettingsStore } from "./store/settingsStore";
import {
  tauriAvailable,
  usePlayerStore,
  type MediaTrack,
  type PlayerTick,
} from "./store/playerStore";

export default function App() {
  usePlaybackSession();
  const activeView = useCatalogStore((state) => state.activeView);
  const hydrate = useCatalogStore((state) => state.hydrate);

  const error = usePlayerStore((state) => state.error);
  const setError = usePlayerStore((state) => state.setError);
  const setStatus = usePlayerStore((state) => state.setStatus);
  const applyTick = usePlayerStore((state) => state.applyTick);
  const applyTracks = usePlayerStore((state) => state.applyTracks);
  const inputOpen = usePlayerStore((state) => state.inputOpen);
  const trackMenuOpen = usePlayerStore((state) => state.trackMenuOpen);
  const statsOpen = usePlayerStore((state) => state.statsOpen);
  const speedMenuOpen = usePlayerStore((state) => state.speedMenuOpen);
  const qualityMenuOpen = usePlayerStore((state) => state.qualityMenuOpen);
  const paused = usePlayerStore((state) => state.paused);
  const duration = usePlayerStore((state) => state.duration);

  const playerView = activeView === "player";

  // Con el reproductor nativo, el vídeo se dibuja **detrás** de la WebView: el
  // documento entero debe ser transparente para que se vea.
  useEffect(() => {
    const root = document.documentElement;
    const body = document.body;
    root.classList.toggle("player-mode", playerView);
    body.classList.toggle("player-mode", playerView);
    return () => {
      root.classList.remove("player-mode");
      body.classList.remove("player-mode");
    };
  }, [playerView]);

  // Auto-ocultado: en el reproductor, reproduciendo y sin el diálogo de fuente.
  // Los paneles NO frenan el auto-ocultado: al quedar inactiva la pantalla se
  // cierran ellos solos, así desaparecen a la vez barra, reloj y paneles.
  // Con un panel abierto se da algo más de margen para poder leerlo.
  const playing = !paused && duration > 0;
  const panelsOpen = trackMenuOpen || statsOpen || speedMenuOpen || qualityMenuOpen;
  const { idle, wake } = useIdleHide(
    playerView && playing && !inputOpen,
    panelsOpen ? 6000 : 3000,
  );

  // Al abrir un panel se reinicia la cuenta atrás con el margen nuevo. No se
  // hace al cerrarlo: si el cierre viene del propio auto-ocultado, despertar
  // aquí volvería a mostrar la barra justo después de esconderse.
  const panelsWereOpen = useRef(false);
  useEffect(() => {
    if (playerView && panelsOpen && !panelsWereOpen.current) wake();
    panelsWereOpen.current = panelsOpen;
  }, [panelsOpen, playerView, wake]);

  // Barra oculta ⇒ ningún panel queda flotando sobre el vídeo.
  useEffect(() => {
    if (!idle) return;
    usePlayerStore.getState().closePanels();
  }, [idle]);

  // Catálogo + continuar viendo desde localStorage. Esperamos a que los ajustes
  // estén cargados para que la Home sepa si TMDB está conectado.
  const settingsLoaded = useSettingsStore((state) => state.loaded);
  useEffect(() => {
    if (settingsLoaded) hydrate();
  }, [settingsLoaded, hydrate]);

  // Ajustes, secretos del almacenamiento privado y migración desde localStorage.
  const loadSettings = useSettingsStore((state) => state.load);
  useEffect(() => {
    void loadSettings();
  }, [loadSettings]);

  // Modo Ahorro de Datos: el store de ajustes alimenta el puente con Media3 y
  // la red se pregunta al plugin nativo (ver `lib/quality`).
  useEffect(() => {
    registerNetworkPrefs(() => useSettingsStore.getState().settings.player);
    void refreshNetworkState();
    const retry = setInterval(() => void refreshNetworkState(), 30_000);
    return () => clearInterval(retry);
  }, []);

  // Eventos de Media3 (siempre escuchando: los ticks también alimentan “continuar viendo”).
  useEffect(() => {
    if (!tauriAvailable()) return;

    const unlisten: Promise<UnlistenFn>[] = [
      listen<PlayerTick>("player://tick", (event) => applyTick(event.payload)),
      listen<MediaTrack[]>("player://tracks", (event) => applyTracks(event.payload)),
      listen<string>("player://error", (event) => setError(event.payload)),
      listen<string>("player://status", (event) => setStatus(event.payload)),
    ];

    return () => {
      void Promise.all(unlisten).then((stops) => stops.forEach((stop) => stop()));
    };
  }, [applyTick, applyTracks, setError, setStatus]);

  return (
    <main
      className={`relative h-screen w-screen overflow-hidden ${
        playerView ? "bg-transparent" : "bg-[#09090f]"
      }`}
    >
      {playerView ? (
        <>
          {/* Capa de toque: un toque muestra/oculta el OSD. */}
          <div
            className="absolute inset-0 z-0"
            onClick={wake}
            onTouchStart={wake}
          />

          <PlayerOSD hidden={idle} onWake={wake} />

          {/* Solo errores: durante la reproducción no se anuncia la fuente. */}
          {!inputOpen && error && (
            <div
              className="pointer-events-none absolute left-1/2 top-0 z-30 w-[min(34rem,calc(100vw-3rem))] -translate-x-1/2 pt-4"
              style={{ paddingTop: "calc(var(--inset-top, 0px) + 1rem)" }}
            >
              <p
                className="truncate rounded-full border border-red-400/20 bg-red-950/70 px-4 py-2 text-center text-xs text-red-100 backdrop-blur-xl"
                title={error}
              >
                {error}
              </p>
            </div>
          )}
        </>
      ) : (
        <HomeView />
      )}

      <SourceDialog />
      <DebridCloudPanel />
      <SettingsPanel />
      <Onboarding />
      <Splash ready={settingsLoaded} />
    </main>
  );
}
