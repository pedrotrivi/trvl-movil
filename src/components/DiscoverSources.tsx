import { useState } from "react";
import type { SourceCandidate, DiscoverReport } from "../services/discover";
import { BoltIcon, DatabaseIcon, PlayIcon, PlusIcon, RefreshIcon } from "./Icons";

interface DiscoverSourcesProps {
  report: DiscoverReport | null;
  /** Candidatos ya filtrados: sin hashes del catálogo/mylist y con el cupo. */
  candidates: SourceCandidate[];
  /** Candidatos que el filtro dejó fuera (repetidos o por cupo). */
  hidden: number;
  loading: boolean;
  error: string | null;
  /** Aviso puntual de resolución (NOT_CACHED, fallo del CDN…). */
  notice?: string | null;
  /** Ofrece «descargar de todos modos» tras un NOT_CACHED. */
  canDownload?: boolean;
  onDownload?: () => void;
  onReload: () => void;
  /** Series: temporada/episodio que se está consultando. */
  season: number;
  episode: number;
  seasons: Array<{ seasonNumber: number; episodeCount: number }>;
  onPickEpisode: (season: number, episode: number) => void;
  /** Hash que se está resolviendo ahora mismo (spinner en su fila). */
  resolvingHash: string | null;
  onPlay: (candidate: SourceCandidate) => void;
  /** Etiqueta de «en cola» cuando la fuente no está en caché. */
  queueLabel: (hash: string) => string | null;
  onQueue: (candidate: SourceCandidate) => void;
  onOpenSettings: () => void;
  /** Proveedor activo (`AllDebrid`, `Real-Debrid`, `TorBox`). */
  provider: string | null;
  /** ¿Hay cuenta de TorBox para saber qué está en caché al instante? */
  cacheKnown: boolean;
  /** Android TV: fila base dentro de `data-tv-scope="detail"`. */
  tvRowBase?: number;
}

const AUDIO_STYLE: Record<string, string> = {
  ES: "border-emerald-400/50 bg-emerald-500/25 text-emerald-100",
  MULTI: "border-blue-400/50 bg-blue-500/25 text-blue-100",
  LAT: "border-amber-400/50 bg-amber-500/20 text-amber-100",
  VO: "border-white/15 bg-white/[0.06] text-white/55",
};

const AUDIO_TITLE: Record<string, string> = {
  ES: "Castellano",
  MULTI: "Multi-audio",
  LAT: "Español latino",
  VO: "Versión original",
};

const AUDIO_LABEL: Record<string, string> = {
  ES: "ES",
  LAT: "LAT",
  MULTI: "MULTI",
  VO: "VO",
};

/** Etiqueta corta del HDR que detectó `release.rs`. */
const hdrLabel = (tag: string): string => {
  if (/dolby.?vision/i.test(tag)) return "DV";
  if (/hdr10\+/i.test(tag)) return "HDR10+";
  if (/hdr10/i.test(tag)) return "HDR";
  return tag.toUpperCase();
};

const num = (value: number): string => (value >= 1000 ? `${Math.round(value / 100) / 10}k` : String(value));

/** Atributos de la rejilla D-pad solo cuando la ficha es la de Android TV. */
function tv(row: number | undefined, col = 0): Record<string, string | number> {
  if (row === undefined) return {};
  return { "data-tv-scope": "detail", "data-tv-row": row, "data-tv-col": col };
}

function DiscoverRow({
  candidate,
  resolving,
  disabled,
  provider,
  cacheKnown,
  onPlay,
  queueLabel,
  onQueue,
  tvRow,
}: {
  candidate: SourceCandidate;
  resolving: boolean;
  disabled: boolean;
  provider: string | null;
  cacheKnown: boolean;
  onPlay: () => void;
  queueLabel: string | null;
  onQueue: () => void;
  tvRow?: number;
}) {
  const playable = Boolean(candidate.directUrl) || candidate.cached || candidate.debrid === "DIRECT";
  return (
    <button
      type="button"
      onClick={playable ? onPlay : undefined}
      disabled={disabled}
      title={candidate.title}
      {...tv(tvRow)}
      className={`group flex w-full items-center gap-2 rounded-xl border border-white/[0.07] bg-white/[0.025] px-2.5 py-2 text-left transition hover:border-indigo-400/40 hover:bg-indigo-500/[0.09] disabled:cursor-default ${
        resolving ? "border-indigo-400/40 bg-indigo-500/[0.09]" : ""
      }`}
    >
      <span
        className={`w-12 shrink-0 rounded-md px-1 py-1 text-center font-mono text-[9px] font-bold uppercase tracking-wider ${
          candidate.quality === "2160p"
            ? "border border-indigo-300/30 bg-indigo-500/25 text-indigo-100"
            : "border border-white/10 bg-white/5 text-white/70"
        }`}
      >
        {candidate.quality}
      </span>

      <div className="min-w-0 flex-1">
        <p className="truncate text-[12.5px] font-medium text-white/85 transition group-hover:text-white">
          {candidate.title}
        </p>
        <div className="mt-1 flex flex-wrap items-center gap-x-1.5 gap-y-1 text-[10.5px] text-white/40">
          {(candidate.hdr ?? []).map((tag) => (
            <span
              key={tag}
              className="rounded border border-violet-300/25 bg-violet-500/20 px-1 py-px text-[9px] font-bold uppercase tracking-wider text-violet-100"
            >
              {hdrLabel(tag)}
            </span>
          ))}
          <span
            title={AUDIO_TITLE[candidate.audio] ?? candidate.audio}
            className={`rounded border px-1 py-px text-[9px] font-bold uppercase tracking-wider ${
              AUDIO_STYLE[candidate.audio] ?? AUDIO_STYLE.VO
            }`}
          >
            {AUDIO_LABEL[candidate.audio] ?? candidate.audio}
          </span>
          {candidate.cached ? (
            <span className="inline-flex items-center gap-0.5 rounded border border-emerald-400/25 bg-emerald-500/15 px-1 py-px text-[9px] font-semibold uppercase tracking-wide text-emerald-300">
              <BoltIcon className="h-2.5 w-2.5" />
              Caché
            </span>
          ) : cacheKnown ? (
            <span className="rounded border border-white/10 bg-white/5 px-1 py-px text-[9px] uppercase tracking-wide text-white/35">
              Sin caché
            </span>
          ) : null}
          {candidate.origin && (
            <span className="uppercase tracking-wide text-white/35">{candidate.origin}</span>
          )}
          {provider && (
            <span className="uppercase tracking-wide text-indigo-200/70">{provider}</span>
          )}
          <span className="font-mono">{candidate.size}</span>
          <span className="font-mono" title="Semillas">
            ▲ {num(candidate.seeders)}
          </span>
          {candidate.tracker && (
            <span className="uppercase tracking-wide">{candidate.tracker}</span>
          )}
          {candidate.episodeMatch && (
            <span className="text-emerald-300/70">episodio exacto</span>
          )}
          {candidate.isPack && <span className="text-white/45">pack temporada</span>}
        </div>
      </div>

      {playable ? (
        <span className="grid h-8 w-8 shrink-0 place-items-center rounded-full border border-white/10 bg-white/5 text-white/70 transition group-hover:border-indigo-400/40 group-hover:bg-indigo-500/25 group-hover:text-white">
          {resolving ? (
            <span className="h-3 w-3 animate-spin rounded-full border-2 border-white/25 border-t-white" />
          ) : (
            <PlayIcon className="ml-0.5 h-3 w-3" />
          )}
        </span>
      ) : (
        <span
          role="button"
          tabIndex={0}
          onClick={(event) => {
            event.stopPropagation();
            if (!disabled && !queueLabel) onQueue();
          }}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.stopPropagation();
              if (!disabled && !queueLabel) onQueue();
            }
          }}
          className="shrink-0 rounded-full border border-amber-300/30 bg-amber-500/15 px-2 py-1 text-[9.5px] font-semibold uppercase tracking-wide text-amber-100"
        >
          {queueLabel ?? (
            <span className="inline-flex items-center gap-1">
              <PlusIcon className="h-2.5 w-2.5" />
              Descargar
            </span>
          )}
        </span>
      )}
    </button>
  );
}

/**
 * Candidatos de Torrentio (TMDB → Torrentio → caché de TorBox) dentro de la
 * ficha, con el mismo lenguaje visual que las fuentes del catálogo.
 *
 * Resolver usa el proveedor Debrid activo de la app, no solo TorBox.
 */
export function DiscoverSources({
  report,
  candidates,
  hidden,
  loading,
  error,
  notice,
  canDownload,
  onDownload,
  onReload,
  season,
  episode,
  seasons,
  onPickEpisode,
  resolvingHash,
  onPlay,
  queueLabel,
  onQueue,
  onOpenSettings,
  provider,
  cacheKnown,
  tvRowBase,
}: DiscoverSourcesProps) {
  const current = seasons.find((entry) => entry.seasonNumber === season);
  const episodeCount = current?.episodeCount ?? 0;
  const [spanishOnly, setSpanishOnly] = useState(true);
  const shown = spanishOnly
    ? candidates.filter((candidate) => candidate.audio === "ES" || candidate.audio === "MULTI")
    : candidates;
  const hiddenLanguage = candidates.length - shown.length;
  // El contador de caché refleja lo visible, no el total que devolvió Torrentio.
  const cachedVisible = shown.filter((candidate) => candidate.cached).length;

  const selectors = seasons.length > 0 ? 2 : 0;
  const topRow = tvRowBase === undefined ? undefined : tvRowBase + selectors;
  // El aviso (y su botón de descarga) ocupa la fila siguiente a los selectores.
  const candidateBase = topRow === undefined ? undefined : topRow + (notice ? 1 : 0) + 1;

  return (
    <div className="mt-3">
      <div className="mb-2 flex flex-wrap items-center justify-between gap-x-3 gap-y-1.5">
        <div className="flex min-w-0 flex-1 basis-full items-center gap-2 min-[420px]:basis-auto">
          <DatabaseIcon className="h-3.5 w-3.5 shrink-0 text-indigo-300/70" />
          <h3 className="shrink-0 text-[10px] font-semibold uppercase tracking-[0.18em] text-white/45">
            Torrentio
          </h3>
          {!loading && report && (
            <span className="truncate font-mono text-[10px] text-white/30">
              {report.title.name}
              {report.title.year ? ` · ${report.title.year}` : ""}
              {cachedVisible > 0 ? ` · ${cachedVisible} en caché` : ""}
            </span>
          )}
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
        <button
          type="button"
          aria-pressed={spanishOnly}
          onClick={() => setSpanishOnly((value) => !value)}
          title="Muestra solo castellano y multi-audio. Si no hay, no rellena con VO ni latino"
          {...tv(tvRowBase, 98)}
          className={`h-6 rounded-full border px-2.5 text-[10px] font-semibold tracking-wide transition ${
            spanishOnly
              ? "border-emerald-400/40 bg-emerald-500/20 text-emerald-100"
              : "border-white/10 bg-white/[0.04] text-white/45 hover:text-white/80"
          }`}
        >
          Solo Castellano
        </button>
        <button
          type="button"
          onClick={onReload}
          disabled={loading}
          aria-label="Buscar de nuevo"
          {...tv(tvRowBase, 99)}
          className="grid h-6 w-6 shrink-0 place-items-center rounded-md text-white/40 transition hover:bg-white/10 hover:text-white disabled:opacity-40"
        >
          <RefreshIcon className={`h-3 w-3 ${loading ? "animate-spin" : ""}`} />
        </button>
        </div>
      </div>

      {seasons.length > 0 && (
        <div className="mb-2 flex flex-col gap-1.5">
          <div className="no-scrollbar -mx-1 flex gap-1.5 overflow-x-auto px-1 pb-0.5">
            {seasons.map((entry, index) => {
              const active = entry.seasonNumber === season;
              return (
                <button
                  key={entry.seasonNumber}
                  type="button"
                  onClick={() => onPickEpisode(entry.seasonNumber, 1)}
                  {...tv(tvRowBase, index)}
                  className={`flex h-7 shrink-0 items-center rounded-full border px-3 text-[10.5px] font-medium transition ${
                    active
                      ? "border-indigo-400/40 bg-indigo-500/20 text-indigo-100"
                      : "border-white/10 bg-white/[0.04] text-white/55 hover:bg-white/10 hover:text-white/85"
                  }`}
                >
                  Temporada {entry.seasonNumber}
                </button>
              );
            })}
          </div>
          {episodeCount > 0 && (
            <div className="no-scrollbar -mx-1 flex gap-1 overflow-x-auto px-1 pb-0.5">
              {Array.from({ length: episodeCount }, (_, index) => index + 1).map((number, index) => {
                const active = number === episode;
                return (
                  <button
                    key={number}
                    type="button"
                    onClick={() => onPickEpisode(season, number)}
                    {...tv(tvRowBase === undefined ? undefined : tvRowBase + 1, index)}
                    className={`flex h-6 min-w-6 shrink-0 items-center justify-center rounded-md border px-1.5 font-mono text-[10px] transition ${
                      active
                        ? "border-indigo-400/40 bg-indigo-500/20 text-indigo-100"
                        : "border-white/10 bg-white/[0.03] text-white/45 hover:bg-white/10 hover:text-white/80"
                    }`}
                    title={`Episodio ${number}`}
                  >
                    {number}
                  </button>
                );
              })}
            </div>
          )}
        </div>
      )}

      {notice && (
        <div className="mb-2 rounded-lg border border-red-400/20 bg-red-950/30 px-3 py-2 text-[11px] text-red-200/85">
          <p>{notice}</p>
          {canDownload && onDownload && (
            <button
              type="button"
              onClick={onDownload}
              {...tv(topRow, 0)}
              className="mt-2 inline-flex h-7 items-center rounded-full border border-amber-300/30 bg-amber-400/15 px-3 text-[10.5px] font-medium text-amber-100 transition hover:bg-amber-400/25"
            >
              Descargar de todos modos
            </button>
          )}
        </div>
      )}

      {loading ? (
        <div className="flex flex-col gap-1.5">
          {[0, 1, 2].map((index) => (
            <div
              key={index}
              className="flex animate-pulse items-center gap-3 rounded-xl border border-white/[0.05] bg-white/[0.02] px-3 py-2.5"
            >
              <span className="h-6 w-[4.6rem] shrink-0 rounded-md bg-white/5" />
              <div className="min-w-0 flex-1 space-y-1.5">
                <span className="block h-2.5 w-3/4 rounded bg-white/5" />
                <span className="block h-2 w-1/2 rounded bg-white/[0.04]" />
              </div>
              <span className="h-4 w-12 shrink-0 rounded-full bg-white/5" />
            </div>
          ))}
        </div>
      ) : error ? (
        <div className="rounded-xl border border-red-400/20 bg-red-950/30 px-4 py-4 text-center">
          <p className="text-[11.5px] text-red-200/85">{error}</p>
          <div className="mt-2 flex items-center justify-center gap-2">
            <button
              type="button"
              onClick={onReload}
              {...tv(topRow, 0)}
              className="h-7 rounded-full border border-white/10 bg-white/5 px-3 text-[10.5px] text-white/70 transition hover:bg-white/10 hover:text-white"
            >
              Reintentar
            </button>
            <button
              type="button"
              onClick={onOpenSettings}
              {...tv(topRow, 1)}
              className="h-7 rounded-full border border-amber-300/30 bg-amber-400/15 px-3 text-[10.5px] font-medium text-amber-100 transition hover:bg-amber-400/25"
            >
              Revisar servicios
            </button>
          </div>
        </div>
      ) : candidates.length === 0 ? (
        <p className="rounded-xl border border-dashed border-white/10 bg-white/[0.02] px-4 py-5 text-center text-[11.5px] text-white/40">
          {hidden > 0
            ? "Todo lo que devolvió Torrentio ya está en tu catálogo o se queda fuera del cupo por resolución."
            : "Torrentio no devolvió fuentes para este título. Prueba con otra temporada o episodio."}
        </p>
      ) : shown.length === 0 ? (
        <p className="rounded-xl border border-dashed border-white/10 bg-white/[0.02] px-4 py-5 text-center text-[11.5px] text-white/40">
          No hay fuentes en castellano — desactiva el filtro para ver VO/Latino
        </p>
      ) : (
        <div className="flex flex-col gap-1.5">
          {shown.map((candidate, index) => (
            <DiscoverRow
              key={candidate.infoHash}
              candidate={candidate}
              resolving={resolvingHash === candidate.infoHash}
              disabled={resolvingHash !== null}
              provider={provider}
              cacheKnown={cacheKnown}
              onPlay={() => onPlay(candidate)}
              queueLabel={queueLabel(candidate.infoHash)}
              onQueue={() => onQueue(candidate)}
              tvRow={candidateBase === undefined ? undefined : candidateBase + index}
            />
          ))}
          {hiddenLanguage > 0 && (
            <p className="mt-1 font-mono text-[9.5px] leading-relaxed text-white/25">
              {hiddenLanguage} {hiddenLanguage === 1 ? "fuente oculta" : "fuentes ocultas"} por Solo Castellano
            </p>
          )}
          {hidden > 0 && (
            <p className="mt-1 font-mono text-[9.5px] leading-relaxed text-white/25">
              {hidden} {hidden === 1 ? "fuente oculta" : "fuentes ocultas"} · ya en tu catálogo/cuenta o fuera
              del cupo (6 ES/MULTI · 2 VO/LAT por resolución)
            </p>
          )}
        </div>
      )}
    </div>
  );
}
