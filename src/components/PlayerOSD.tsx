import type { ReactNode } from "react";
import { audioBadge, displayTitle, formatRemaining, formatTime, isHdr, prettyTitle, qualityLabel, techSubtitle } from "../lib/format";
import { cancelUpNext, useUpNextStore } from "../lib/upNext";
import { backToHome, playNextEpisode, useCatalogStore } from "../store/catalogStore";
import { seekBy, togglePause, toggleResize, usePlayerStore } from "../store/playerStore";
import { SeekBar } from "./SeekBar";
import { QualityMenu } from "./QualityMenu";
import { SpeedMenu } from "./SpeedMenu";
import { StatsPanel } from "./StatsPanel";
import { TrackPanel } from "./TrackPanel";
import { VolumeControl } from "./VolumeControl";
import {
  Back10Icon,
  BoltIcon,
  ChevronLeftIcon,
  ChevronRightIcon,
  Forward10Icon,
  PauseIcon,
  PlayIcon,
  StatsIcon,
  SubtitlesIcon,
} from "./Icons";

interface PlayerOSDProps {
  hidden: boolean;
  onWake: () => void;
}

function Pill({
  children,
  tone = "glass",
  onClick,
  title,
}: {
  children: ReactNode;
  tone?: "glass" | "emerald" | "indigo";
  onClick?: () => void;
  title?: string;
}) {
  const tones = {
    glass: "border-white/10 bg-white/5 text-white/75 active:bg-white/10 active:text-white",
    emerald: "border-emerald-400/25 bg-emerald-500/10 text-emerald-200",
    indigo: "border-indigo-400/30 bg-indigo-500/15 text-indigo-200",
  } as const;

  const shared = `pointer-events-auto flex h-8 items-center gap-1.5 rounded-full border px-3 text-[11px] font-medium backdrop-blur-xl transition ${tones[tone]}`;

  if (onClick) {
    return (
      <button type="button" onClick={onClick} title={title} className={shared}>
        {children}
      </button>
    );
  }
  return (
    <span title={title} className={shared}>
      {children}
    </span>
  );
}

export function PlayerOSD({ hidden, onWake }: PlayerOSDProps) {
  const source = usePlayerStore((state) => state.source);
  const paused = usePlayerStore((state) => state.paused);
  const duration = usePlayerStore((state) => state.duration);
  const status = usePlayerStore((state) => state.status);
  const error = usePlayerStore((state) => state.error);
  const resizeMode = usePlayerStore((state) => state.resizeMode);
  const timePos = usePlayerStore((state) => state.timePos);
  const bufferPercent = usePlayerStore((state) => state.bufferPercent);
  const filename = usePlayerStore((state) => state.filename);
  const mediaTitle = usePlayerStore((state) => state.mediaTitle);
  const videoHeight = usePlayerStore((state) => state.videoHeight);
  const videoGamma = usePlayerStore((state) => state.videoGamma);
  const audioCodec = usePlayerStore((state) => state.audioCodec);
  const audioLang = usePlayerStore((state) => state.audioLang);
  const audioChannels = usePlayerStore((state) => state.audioChannels);
  const trackMenuOpen = usePlayerStore((state) => state.trackMenuOpen);
  const statsOpen = usePlayerStore((state) => state.statsOpen);
  const setTrackMenuOpen = usePlayerStore((state) => state.setTrackMenuOpen);
  const setStatsOpen = usePlayerStore((state) => state.setStatsOpen);

  // Metadatos del catálogo: tienen prioridad sobre lo que deduce Media3.
  const playback = useCatalogStore((state) => state.playback);

  // La fuente (hoster, CDN o nombre del archivo) nunca se muestra al
  // reproducir: solo el título, la temporada/episodio y el año.
  const rawName = displayTitle(mediaTitle, filename, source);
  const title = playback?.item.title || prettyTitle(rawName) || "Sin título";
  const episodeTag =
    playback?.source.season && playback.source.episode
      ? `T${playback.source.season} · E${playback.source.episode}`
      : null;
  const subtitle = playback
    ? [episodeTag, playback.item.year].filter(Boolean).join(" · ")
    : techSubtitle(rawName);
  // Serie con más episodios en el catálogo: ofrecer el salto al siguiente.
  const cue = useUpNextStore((state) => state.cue);
  const canNext = Boolean(playback?.item.kind === "tv" && playback.source.season && playback.source.episode);
  const quality = playback
    ? playback.source.quality === "4K Remux"
      ? "4K"
      : playback.source.quality
    : qualityLabel(videoHeight, videoGamma);
  const hdr = playback ? playback.source.hdr !== "SDR" : isHdr(videoGamma);
  const audio = playback ? playback.source.audio : audioBadge(audioLang, audioCodec, audioChannels);
  const hdrLabel = playback?.source.hdr === "Dolby Vision" ? "DV" : "HDR";

  const buffering = duration > 0 && !paused && bufferPercent < 100;
  // Aún no hay nada que reproducir (resolviendo el hoster o arrancando el
  // vídeo): se dice claramente en vez de dejar la pantalla en negro.
  const preparing = duration === 0 && !error;

  const chrome = `transition-all duration-300 ease-out ${
    hidden ? "pointer-events-none -translate-y-2 opacity-0" : "translate-y-0 opacity-100"
  }`;

  return (
    <>
      {preparing && (
        <div className="pointer-events-none absolute inset-0 z-10 grid place-items-center px-6">
          <p className="flex max-w-[min(30rem,80vw)] items-center gap-2.5 rounded-full border border-white/10 bg-black/60 px-4 py-2 text-center text-[11.5px] text-white/75 backdrop-blur-xl">
            <span className="h-3 w-3 shrink-0 animate-spin rounded-full border-2 border-white/25 border-t-white/80" />
            <span className="truncate" title={status ?? undefined}>
              {status || "Preparando el vídeo…"}
            </span>
          </p>
        </div>
      )}

      {/* ---------- Barra superior ---------- */}
      <header
        className={`absolute inset-x-0 top-0 z-20 bg-gradient-to-b from-black/85 via-black/40 to-transparent pb-14 safe-top ${chrome}`}
        onTouchStart={onWake}
      >
        <div className="safe-left safe-right flex items-start justify-between gap-4 px-4 pt-2.5">
          <div className="flex min-w-0 items-start gap-2.5">
            <button
              type="button"
              onClick={() => void backToHome()}
              className="pointer-events-auto flex h-9 shrink-0 items-center gap-1 rounded-full border border-white/10 bg-white/5 pl-2 pr-3 text-xs font-medium text-white/80 backdrop-blur-xl transition active:bg-white/10 active:text-white"
            >
              <ChevronLeftIcon className="h-4 w-4" />
              Volver
            </button>

            <div className="min-w-0">
              <div className="flex items-center gap-1.5">
                <h1
                  className="truncate text-[16px] font-semibold leading-tight tracking-tight text-white drop-shadow"
                  title={filename || title}
                >
                  {title}
                </h1>
                {hdr && (
                  <span className="shrink-0 rounded-md border border-indigo-400/30 bg-indigo-500/15 px-1.5 py-0.5 text-[9px] font-bold uppercase tracking-wider text-indigo-200">
                    {hdrLabel}
                  </span>
                )}
                {quality && !hdr && (
                  <span className="shrink-0 rounded-md border border-white/10 bg-white/5 px-1.5 py-0.5 text-[9px] font-bold uppercase tracking-wider text-white/60">
                    {quality}
                  </span>
                )}
              </div>
              {subtitle && (
                <p className="mt-0.5 truncate text-[11px] text-white/45" title={subtitle}>
                  {subtitle}
                </p>
              )}
            </div>
          </div>

          <div className="flex shrink-0 items-center gap-1.5 sm:gap-2">
            <Pill
              onClick={() => void toggleResize()}
              title={
                resizeMode === "zoom"
                  ? "Rellenar la pantalla (recorta los bordes). Toca para ajustar sin recortar."
                  : "Ajustar sin recortar (deja barras). Toca para rellenar la pantalla."
              }
            >
              {resizeMode === "zoom" ? "Rellenar" : "Ajustar"}
            </Pill>
            {canNext && (
              <Pill
                tone="indigo"
                onClick={() => void playNextEpisode()}
                title="Buscar y reproducir el siguiente episodio en castellano, con la misma calidad"
              >
                Siguiente
                <ChevronRightIcon className="h-3.5 w-3.5" />
              </Pill>
            )}
            {buffering && (
              <Pill tone="emerald" title="Búfer de reproducción">
                <BoltIcon className="h-3 w-3" />
                {`${bufferPercent.toFixed(0)}%`}
              </Pill>
            )}
          </div>
        </div>
      </header>

      {cue && (
        <div className="pointer-events-auto absolute bottom-24 right-4 z-30 w-[min(20rem,calc(100vw-2rem))] rounded-2xl border border-white/10 bg-[#0d0d16]/90 p-3.5 shadow-[0_18px_50px_rgba(0,0,0,0.55)] backdrop-blur-xl">
          <p className="text-[10px] font-semibold uppercase tracking-[0.16em] text-white/40">A continuación</p>
          <p className="mt-1 text-[14px] font-semibold text-white">{cue.label}</p>
          <p className="mt-0.5 text-[12px] text-white/50">
            {cue.busy ? "Buscando la misma calidad en castellano…" : "En pausa. Al reanudar pasa al siguiente."}
          </p>
          <div className="mt-3 flex gap-2">
            <button
              type="button"
              onClick={() => void playNextEpisode()}
              className="rounded-full bg-white px-3 py-1.5 text-[12px] font-semibold text-black"
            >
              Reproducir ahora
            </button>
            <button
              type="button"
              onClick={cancelUpNext}
              className="rounded-full border border-white/15 px-3 py-1.5 text-[12px] text-white/70"
            >
              Cancelar
            </button>
          </div>
        </div>
      )}

      {/* ---------- Barra inferior ---------- */}
      <footer
        className={`osd-footer absolute inset-x-0 bottom-0 z-20 bg-gradient-to-t from-black/90 via-black/45 to-transparent pt-14 safe-bottom ${chrome}`}
        onTouchStart={onWake}
      >
        <div className="safe-left safe-right px-3 pb-3 sm:px-4">
          {/* Tiempos sobre la barra: en móvil no caben al lado de los botones.
              El corte es `lg`: en horizontal de tableta (640–1024px) tampoco
              caben junto a los controles. */}
          <div className="mb-1 flex items-center justify-between px-0.5 font-mono text-[10.5px] tabular-nums text-white/70 lg:hidden">
            <span>{formatTime(timePos)}</span>
            <span className="text-white/40">
              {formatRemaining(timePos, duration)} · {formatTime(duration)}
            </span>
          </div>

          <SeekBar timePos={timePos} duration={duration} bufferPercent={bufferPercent} />

          <div className="mt-1.5 flex items-center gap-1.5 sm:gap-2">
            {/* Play / pausa */}
            <button
              type="button"
              onClick={() => void togglePause()}
              aria-label={paused ? "Reproducir" : "Pausar"}
              className="pointer-events-auto grid h-11 w-11 shrink-0 place-items-center rounded-full bg-gradient-to-br from-indigo-500 to-purple-600 text-white shadow-[0_8px_24px_rgba(99,102,241,0.45)] transition active:scale-95 sm:h-12 sm:w-12"
            >
              {paused ? <PlayIcon className="ml-0.5 h-5 w-5" /> : <PauseIcon className="h-5 w-5" />}
            </button>

            <button
              type="button"
              onClick={() => void seekBy(-10)}
              aria-label="Retroceder 10 segundos"
              className="pointer-events-auto grid h-10 w-10 shrink-0 place-items-center rounded-full text-white/75 transition active:bg-white/10 active:text-white"
            >
              <Back10Icon className="h-5 w-5" />
            </button>
            <button
              type="button"
              onClick={() => void seekBy(10)}
              aria-label="Avanzar 10 segundos"
              className="pointer-events-auto grid h-10 w-10 shrink-0 place-items-center rounded-full text-white/75 transition active:bg-white/10 active:text-white"
            >
              <Forward10Icon className="h-5 w-5" />
            </button>

            {/* El slider de volumen solo en pantallas anchas: en el móvil el
                volumen lo lleva el sistema y robaba el sitio a los paneles. */}
            <div className="pointer-events-auto ml-0.5 hidden sm:block">
              <VolumeControl />
            </div>

            <div className="ml-auto flex items-center gap-1.5 sm:gap-2">
              <div className="pointer-events-auto hidden pr-2 font-mono text-xs tabular-nums text-white/85 lg:block">
                {formatTime(timePos)}
                <span className="mx-1.5 text-white/30">/</span>
                <span className="text-white/45">
                  {formatRemaining(timePos, duration)} · {formatTime(duration)}
                </span>
              </div>

              <div className="pointer-events-auto relative">
                <button
                  type="button"
                  onClick={() => {
                    setTrackMenuOpen(false);
                    setStatsOpen(!statsOpen);
                  }}
                  aria-label="Estadísticas"
                  aria-expanded={statsOpen}
                  className={`grid h-10 w-10 place-items-center rounded-full border transition ${
                    statsOpen
                      ? "border-indigo-400/40 bg-indigo-500/20 text-indigo-200"
                      : "border-white/10 bg-white/5 text-white/75 active:bg-white/10 active:text-white"
                  }`}
                >
                  <StatsIcon className="h-[18px] w-[18px]" />
                </button>
              </div>

              <div className="pointer-events-auto relative">
                <button
                  type="button"
                  onClick={() => {
                    setStatsOpen(false);
                    setTrackMenuOpen(!trackMenuOpen);
                  }}
                  aria-label="Ajustes de pista"
                  aria-expanded={trackMenuOpen}
                  className={`grid h-10 w-10 place-items-center rounded-full border transition ${
                    trackMenuOpen
                      ? "border-indigo-400/40 bg-indigo-500/20 text-indigo-200"
                      : "border-white/10 bg-white/5 text-white/75 active:bg-white/10 active:text-white"
                  }`}
                >
                <SubtitlesIcon className="h-[18px] w-[18px]" />
                </button>
              </div>

              <div className="pointer-events-auto">
                <QualityMenu />
              </div>

              <div className="pointer-events-auto">
                <SpeedMenu />
              </div>
            </div>
          </div>

          {/* Audio de la pista actual (compacto) */}
          {audio && (
            <p className="osd-audio mt-1 truncate text-right font-mono text-[9.5px] uppercase tracking-wide text-white/35">
              {audio}
            </p>
          )}
        </div>

        {/* Los paneles se anclan al pie completo, no al botón que los abre:
            así el borde derecho coincide con el de la pantalla y no se salen
            por la izquierda en móvil vertical. */}
        <StatsPanel />
        <TrackPanel />
      </footer>
    </>
  );
}
