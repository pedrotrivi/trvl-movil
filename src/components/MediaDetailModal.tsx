import { useEffect, useMemo, useState } from "react";
import {
  bestSource,
  groupByEpisode,
  hdrBadge,
  isSeasonPack,
  sourceForEpisode,
  sourcesFor,
  type CatalogSource,
} from "../data/catalogSources";
import { useDiscoverSources } from "../hooks/useDiscoverSources";
import { pickAutoplay } from "../lib/autoplay";
import { audioOfCandidate, hdrOfCandidate, qualityOfCandidate } from "../lib/candidateSource";
import { formatRuntime, formatTime } from "../lib/format";
import { dataSaverReason, effectiveQualityCap, qualityAlternatives, qualityKey } from "../lib/quality";
import { applyTorboxQuota, hashesOfUris } from "../lib/sourceQuota";
import { errorMessage, tauriAvailable } from "../lib/tauri";
import {
  listAccountHashes,
  queueUncachedSource,
  resolveSource,
  type SourceCandidate,
} from "../services/discover";
import { loadDetails, loadFlatSeason, loadSeason, loadSeasonList, type CatalogItem, type EpisodeInfo, type SeasonSummary } from "../services/tmdb";
import { playStream, useCatalogStore } from "../store/catalogStore";
import { usePlayerStore } from "../store/playerStore";
import {
  effectiveProvider,
  openSettings,
  providerName,
  providerReady,
  useSettingsStore,
} from "../store/settingsStore";
import { DiscoverSources } from "./DiscoverSources";
import {
  BoltIcon,
  CheckIcon,
  ChevronRightIcon,
  CloseIcon,
  DatabaseIcon,
  PlayIcon,
  PlusIcon,
  StarIcon,
} from "./Icons";

/** Referencia estable: un `[]` nuevo en el selector de Zustand re-renderiza sin parar. */
const NO_NEBULA_SOURCES: CatalogSource[] = [];

const qualityText = (source: CatalogSource): string =>
  source.quality === "4K Remux" ? "4K REMUX" : source.quality.toUpperCase();

function providerOf(source: CatalogSource): "debrid" | "demo" | "direct" {
  if (source.uri.startsWith("magnet:") || source.uri.startsWith("nebula://")) return "debrid";
  if (source.uri.startsWith("demo:")) return "demo";
  return "direct";
}

type ProviderTab = "catalog" | "discover";


function SourceRow({ source, onPlay }: { source: CatalogSource; onPlay: () => void }) {
  const provider = providerOf(source);
  const hdr = hdrBadge(source.hdr);

  return (
    <button
      type="button"
      onClick={onPlay}
      title={provider === "demo" ? "Fuente de ejemplo (no reproduce)" : source.label}
      className="flex w-full items-center gap-3 rounded-xl border border-white/[0.07] bg-white/[0.025] px-3 py-2.5 text-left transition active:bg-indigo-500/[0.09]"
    >
      <span
        className={`min-w-[4.6rem] shrink-0 rounded-md px-2 py-1 text-center font-mono text-[9.5px] font-bold uppercase tracking-wider ${
          source.quality === "4K Remux"
            ? "border border-indigo-300/30 bg-indigo-500/25 text-indigo-100"
            : "border border-white/10 bg-white/5 text-white/70"
        }`}
      >
        {qualityText(source)}
      </span>

      <div className="min-w-0 flex-1">
        <p className="truncate text-[12.5px] font-medium text-white/85">{source.label}</p>
        <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-[10.5px] text-white/40">
          {hdr && (
            <span className="rounded border border-violet-300/25 bg-violet-500/20 px-1 py-px text-[9px] font-bold uppercase tracking-wider text-violet-100">
              {hdr}
            </span>
          )}
          {!hdr && <span className="text-white/30">SDR</span>}
          <span className="text-white/25">·</span>
          <span className="text-white/60">{source.audio}</span>
          {source.audioCodec && <span className="text-white/35">{source.audioCodec}</span>}
          <span className="text-white/25">·</span>
          <span className="font-mono">{source.size}</span>
        </div>
      </div>

      {provider === "debrid" && (
        <span className="flex shrink-0 items-center gap-1 rounded-full border border-emerald-400/25 bg-emerald-500/15 px-2 py-0.5 text-[9.5px] font-semibold uppercase tracking-wide text-emerald-300">
          <BoltIcon className="h-2.5 w-2.5" />
          Debrid
        </span>
      )}
      {provider === "direct" && (
        <span className="shrink-0 rounded-full border border-white/10 bg-white/5 px-2 py-0.5 text-[9.5px] uppercase tracking-wide text-white/45">
          Proxy
        </span>
      )}
      {provider === "demo" && (
        <span className="shrink-0 rounded-full border border-amber-400/25 bg-amber-500/15 px-2 py-0.5 text-[9.5px] uppercase tracking-wide text-amber-200">
          Demo
        </span>
      )}

      <span className="grid h-8 w-8 shrink-0 place-items-center rounded-full border border-white/10 bg-white/5 text-white/70">
        <PlayIcon className="ml-0.5 h-3 w-3" />
      </span>
    </button>
  );
}

/**
 * Navegador de temporadas/episodios de una serie.
 *
 * Los episodios del catálogo aportan la fuente (tamaño, códec, enlace); TMDB
 * aporta el título, la sinopsis y la miniatura de cada capítulo. Si TMDB no
 * está configurado se muestran igualmente los episodios del catálogo.
 */
function SeasonBrowser({
  item,
  sources,
  onPlay,
}: {
  item: CatalogItem;
  sources: CatalogSource[];
  onPlay: (source: CatalogSource, season: number, episode: number) => void;
}) {
  // Temporadas del catálogo. Si la serie solo trae un pack (sin episodios
  // sueltos), se usa la lista de TMDB para poder navegar capítulo a capítulo.
  const hasEpisodes = sources.some((source) => source.season && source.episode);
  const [tmdbSeasons, setTmdbSeasons] = useState<SeasonSummary[]>([]);
  useEffect(() => {
    if (hasEpisodes) {
      setTmdbSeasons([]);
      return;
    }
    let cancelled = false;
    void loadSeasonList(item.tmdbId).then((list) => {
      if (!cancelled) setTmdbSeasons(list);
    });
    return () => {
      cancelled = true;
    };
  }, [item.tmdbId, hasEpisodes]);

  const seasons = useMemo(() => {
    const set = new Set<number>();
    for (const source of sources) {
      if (source.season && source.episode) set.add(source.season);
    }
    if (set.size === 0) {
      for (const entry of tmdbSeasons) set.add(entry.seasonNumber);
    }
    return [...set].sort((a, b) => a - b);
  }, [sources, tmdbSeasons]);
  const [season, setSeason] = useState(seasons[0] ?? 1);
  useEffect(() => {
    if (!seasons.includes(season)) setSeason(seasons[0] ?? 1);
  }, [seasons, season]);

  // Reparto de episodios del catálogo: cuántos tiene cada temporada. Sirve
  // para situar una temporada "extra" dentro del listado plano de TMDB.
  const layout = useMemo(() => {
    const counts = new Map<number, number>();
    for (const source of sources) {
      if (!source.season || !source.episode) continue;
      counts.set(source.season, Math.max(counts.get(source.season) ?? 0, source.episode));
    }
    return [...counts.entries()]
      .sort((a, b) => a[0] - b[0])
      .map(([number, episodes]) => ({ season: number, episodes }));
  }, [sources]);

  const [meta, setMeta] = useState<EpisodeInfo[]>([]);
  useEffect(() => {
    let cancelled = false;
    setMeta([]);
    void (async () => {
      // Camino normal: TMDB publica esa temporada.
      const direct = await loadSeason(item.tmdbId, season);
      if (cancelled) return;
      if (direct.length > 0) {
        setMeta(direct);
        return;
      }
      // La carpeta reparte la serie en más temporadas que TMDB: se usa el
      // listado plano para que también haya miniaturas y sinopsis.
      const flat = await loadFlatSeason(item.tmdbId, layout, season);
      if (!cancelled) setMeta(flat);
    })();
    return () => {
      cancelled = true;
    };
  }, [item.tmdbId, season, layout]);

  // Fuentes del episodio agrupadas: si hay varias calidades, se usa la mejor.
  const byEpisode = useMemo(() => {
    const map = new Map<number, CatalogSource[]>();
    for (const source of sources) {
      if (source.season !== season || !source.episode) continue;
      map.set(source.episode, [...(map.get(source.episode) ?? []), source]);
    }
    return map;
  }, [sources, season]);

  const episodes = useMemo(() => {
    const numbers = new Set<number>(meta.map((entry) => entry.episodeNumber));
    for (const number of byEpisode.keys()) numbers.add(number);
    return [...numbers].sort((a, b) => a - b);
  }, [meta, byEpisode]);

  return (
    <div className="mt-5">
      <div className="mb-2 flex items-center justify-between">
        <h3 className="text-[10px] font-semibold uppercase tracking-[0.18em] text-white/45">Capítulos</h3>
        <span className="font-mono text-[10px] text-white/30">
          {seasons.length} {seasons.length === 1 ? "temporada" : "temporadas"}
        </span>
      </div>

      <div className="no-scrollbar -mx-1 mb-3 flex gap-1.5 overflow-x-auto px-1 pb-1">
        {seasons.map((number) => {
          const active = number === season;
          return (
            <button
              key={number}
              type="button"
              onClick={() => setSeason(number)}
              className={`flex h-7 shrink-0 items-center rounded-full border px-3 text-[10.5px] font-medium transition ${
                active
                  ? "border-indigo-400/40 bg-indigo-500/20 text-indigo-100"
                  : "border-white/10 bg-white/[0.04] text-white/55 active:bg-white/10"
              }`}
            >
              Temporada {number}
            </button>
          );
        })}
      </div>

      {episodes.length === 0 ? (
        <p className="rounded-xl border border-dashed border-white/10 bg-white/[0.02] px-4 py-5 text-center text-[11.5px] text-white/40">
          Esta temporada todavía no tiene fuentes en tu catálogo.
        </p>
      ) : (
        <div className="flex flex-col gap-1.5">
          {episodes.map((number) => {
            const info = meta.find((entry) => entry.episodeNumber === number);
            // Su propia fuente o, si no la hay, el pack de la temporada que lo
            // contenga (Rust elige luego el capítulo dentro del magnet).
            const exact = byEpisode.get(number) ?? [];
            const source = bestSource(exact) ?? sourceForEpisode(sources, season, number);
            const fromPack = exact.length === 0 && source !== null;
            const label = info?.name ?? source?.label ?? `Episodio ${number}`;
            return (
              <div
                key={number}
                className="flex items-center gap-3 rounded-xl border border-white/[0.07] bg-white/[0.02] p-2.5 transition active:bg-indigo-500/[0.06]"
              >
                <span className="relative aspect-video w-24 shrink-0 overflow-hidden rounded-lg border border-white/10 bg-white/[0.04]">
                  {info?.still ? (
                    <img
                      src={info.still}
                      alt=""
                      aria-hidden="true"
                      draggable={false}
                      loading="lazy"
                      className="h-full w-full object-cover"
                    />
                  ) : (
                    <span className="grid h-full w-full place-items-center font-mono text-[13px] font-bold text-white/20">
                      E{number}
                    </span>
                  )}
                  <span className="absolute left-1 top-1 rounded bg-black/70 px-1 py-px font-mono text-[9px] font-bold text-white/80">
                    E{number}
                  </span>
                </span>

                <div className="min-w-0 flex-1">
                  <p className="truncate text-[12.5px] font-medium text-white/85">{label}</p>
                  {info?.overview ? (
                    <p className="mt-0.5 line-clamp-2 text-[10.5px] leading-relaxed text-white/40 landscape:line-clamp-1">
                      {info.overview}
                    </p>
                  ) : null}
                  <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-[10px] text-white/35">
                    {source ? (
                      <>
                        <span
                          className={`rounded px-1 py-px font-mono text-[9px] font-bold uppercase tracking-wider ${
                            source.quality === "4K Remux"
                              ? "border border-indigo-300/30 bg-indigo-500/25 text-indigo-100"
                              : "border border-white/10 bg-white/5 text-white/65"
                          }`}
                        >
                          {qualityText(source)}
                        </span>
                        <span className="font-mono text-white/55">{source.size}</span>
                        {source.audioCodec && <span className="text-white/45">{source.audioCodec}</span>}
                        <span className="text-white/30">{source.audio}</span>
                        {fromPack && (
                          <span className="rounded border border-amber-300/25 bg-amber-400/10 px-1 py-px font-mono text-[9px] font-bold uppercase tracking-wider text-amber-200/80">
                            Pack
                          </span>
                        )}
                      </>
                    ) : (
                      <span className="text-amber-300/50">Sin fuente en el catálogo</span>
                    )}
                  </div>
                </div>

                {source ? (
                  <button
                    type="button"
                    onClick={() => onPlay(source, season, number)}
                    aria-label={`Reproducir T${season} E${number}`}
                    className="grid h-8 w-8 shrink-0 place-items-center rounded-full border border-white/10 bg-white/5 text-white/70 transition active:bg-indigo-500/25 active:text-white"
                  >
                    <PlayIcon className="ml-0.5 h-3 w-3" />
                  </button>
                ) : null}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}

export function MediaDetailModal() {
  const detail = useCatalogStore((state) => state.detail);
  const closeDetail = useCatalogStore((state) => state.closeDetail);
  const catalog = useCatalogStore((state) => state.catalog);
  const continueList = useCatalogStore((state) => state.continueList);
  const watchlist = useCatalogStore((state) => state.watchlist);
  const toggleWatchlist = useCatalogStore((state) => state.toggleWatchlist);
  const openDetail = useCatalogStore((state) => state.openDetail);
  const setInputOpen = usePlayerStore((state) => state.setInputOpen);

  const [runtime, setRuntime] = useState<number | undefined>(undefined);

  useEffect(() => {
    setRuntime(detail?.runtime);
    if (!detail) return;
    let cancelled = false;
    void loadDetails(detail).then((info) => {
      if (!cancelled && info.runtime) setRuntime(info.runtime);
    });
    return () => {
      cancelled = true;
    };
  }, [detail]);

  const nebulaSources = useCatalogStore((state) =>
    detail ? (state.nebulaByTmdb[detail.tmdbId] ?? NO_NEBULA_SOURCES) : NO_NEBULA_SOURCES,
  );
  const loadNebulaTitle = useCatalogStore((state) => state.loadNebulaTitle);
  const sources = useMemo(() => {
    if (!detail) return [];
    const base = sourcesFor(detail.tmdbId, catalog);
    if (nebulaSources.length === 0) return base;
    const seen = new Set(base.map((source) => source.uri));
    return [...base, ...nebulaSources.filter((source) => !seen.has(source.uri))];
  }, [detail, catalog, nebulaSources]);
  useEffect(() => {
    if (detail) void loadNebulaTitle(detail.tmdbId);
  }, [detail, loadNebulaTitle]);

  // Una serie con episodios se navega por temporada/episodio; una película o un
  // título sin episodios sigue mostrando la lista plana de siempre.
  const groups = useMemo(
    () => (detail?.kind === "tv" ? groupByEpisode(sources) : []),
    [detail?.kind, sources],
  );
  const [episodeId, setEpisodeId] = useState<string | null>(null);
  const [synopsisOpen, setSynopsisOpen] = useState(false);
  useEffect(() => setEpisodeId(null), [detail?.key]);
  useEffect(() => setSynopsisOpen(false), [detail?.key]);

  // Temporadas con episodios en el catálogo: activan la vista de serie.
  const seasonNumbers = useMemo(() => {
    const set = new Set<number>();
    for (const source of sources) {
      if (source.season && source.episode) set.add(source.season);
    }
    return [...set].sort((a, b) => a - b);
  }, [sources]);

  // En una serie, el botón grande arranca el primer episodio disponible.
  const firstEpisode = useMemo(() => {
    if (detail?.kind !== "tv") return null;
    const episodes = sources.filter((source) => source.season && source.episode);
    if (episodes.length > 0) {
      const first = [...episodes].sort(
        (a, b) => (a.season ?? 0) - (b.season ?? 0) || (a.episode ?? 0) - (b.episode ?? 0),
      )[0];
      const source =
        bestSource(
          episodes.filter(
            (candidate) => candidate.season === first.season && candidate.episode === first.episode,
          ),
        ) ?? first;
      return { source, season: first.season!, episode: first.episode! };
    }
    // Serie que solo trae un pack de temporada: se arranca por el capítulo 1.
    const pack = sourceForEpisode(sources, 1, 1);
    return pack ? { source: pack, season: 1, episode: 1 } : null;
  }, [detail?.kind, sources]);

  // Packs y enlaces sueltos (sin número de episodio) de una serie.
  const extras = useMemo(
    () => sources.filter((source) => !source.season || !source.episode),
    [sources],
  );

  // --- Buscar fuentes (Torrentio + Debrid activo) -------------------------
  const audioLang = useSettingsStore((state) => state.settings.player.audioLang);
  const autoplay = useSettingsStore((state) => state.settings.player.autoplayBestEs);
  const playerPrefs = useSettingsStore((state) => state.settings.player);
  /** Techo de resolución del Modo Ahorro de Datos (ver `lib/quality`). */
  const cap = effectiveQualityCap(playerPrefs);
  const savingActive = cap !== "auto";
  const patchSettings = useSettingsStore((state) => state.patch);
  const tmdbReady = useSettingsStore((state) => state.secrets.tmdb?.configured === true);
  const activeProvider = useSettingsStore((state) => effectiveProvider(state));
  const torboxReady = useSettingsStore((state) => providerReady(state, "torbox"));

  const [providerTab, setProviderTab] = useState<ProviderTab>("catalog");
  const [discoverSeason, setDiscoverSeason] = useState(1);
  const [discoverEpisode, setDiscoverEpisode] = useState(1);
  const [discoverSeasons, setDiscoverSeasons] = useState<SeasonSummary[]>([]);
  const [resolvingHash, setResolvingHash] = useState<string | null>(null);
  const [discoverNotice, setDiscoverNotice] = useState<string | null>(null);
  const [downloadCandidate, setDownloadCandidate] = useState<SourceCandidate | null>(null);
  /** Fuentes puestas en cola (sin caché) con su etiqueta de estado. */
  const [queuedSources, setQueuedSources] = useState<Record<string, string>>({});
  /** Hashes que ya están en la cuenta de TorBox (`mylist`). */
  const [accountHashes, setAccountHashes] = useState<string[]>([]);

  // Sin claves (o fuera de la app) no se lanza la búsqueda: el panel explica
  // qué falta en vez de enseñar un error de red.
  const discoverEnabled =
    detail !== null && detail.kind !== "collection" && tmdbReady && activeProvider !== null && tauriAvailable();

  const discover = useDiscoverSources({
    item: detail,
    season: discoverSeason,
    episode: discoverEpisode,
    audioLang,
    enabled: discoverEnabled,
  });

  // Hashes de `mylist`: se cargan al abrir la ficha y al pulsar «actualizar».
  useEffect(() => {
    if (!detail || !torboxReady || !tauriAvailable()) {
      setAccountHashes([]);
      return;
    }
    let cancelled = false;
    void listAccountHashes().then((hashes) => {
      if (!cancelled) setAccountHashes(hashes);
    });
    return () => {
      cancelled = true;
    };
    // `detail?.key` reconstruye la lista al cambiar de título; `torboxReady`
    // cuando se conecta la cuenta sin reiniciar la app.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [detail?.key, torboxReady]);

  // Hashes ya presentes en el catálogo (fuentes propias / DMM importadas) más
  // los de la cuenta. Se excluyen ANTES de contar para el cupo.
  const knownHashes = useMemo(() => {
    const set = hashesOfUris(sources.map((source) => source.uri));
    for (const hash of accountHashes) {
      const clean = hash.trim().toLowerCase();
      if (clean) set.add(clean);
    }
    return set;
  }, [sources, accountHashes]);

  // Cupo solo para discover: las fuentes del catálogo siguen sin recortarse.
  const discoverQuota = useMemo(
    () => applyTorboxQuota(discover.report?.candidates ?? [], knownHashes),
    [discover.report, knownHashes],
  );

  /**
   * Menú de calidad del OSD: se guardan las mejores fuentes por resolución del
   * episodio que se va a reproducir (catálogo + discover) para poder cambiar de
   * calidad en el reproductor sin volver a buscar.
   */
  useEffect(() => {
    if (!detail) return;
    const season = detail.kind === "tv" ? discoverSeason : undefined;
    const episode = detail.kind === "tv" ? discoverEpisode : undefined;
    usePlayerStore.getState().setAlternatives(
      qualityAlternatives({
        catalog: sources,
        candidates: discover.report?.candidates ?? [],
        season,
        episode,
      }),
      qualityKey(detail.key, season, episode),
    );
    // `detail` cambia de identidad al abrir otra ficha; `discoverSeason/Episode`
    // cuando el panel de fuentes pide otro capítulo.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [detail?.key, sources, discover.report, discoverSeason, discoverEpisode]);

  // Temporadas reales de TMDB para el selector del panel de fuentes.
  useEffect(() => {
    if (!detail || detail.kind !== "tv") {
      setDiscoverSeasons([]);
      return;
    }
    let cancelled = false;
    void loadSeasonList(detail.tmdbId).then((list) => {
      if (!cancelled) setDiscoverSeasons(list);
    });
    return () => {
      cancelled = true;
    };
  }, [detail?.tmdbId, detail?.kind]);

  // Al abrir otra ficha: pestaña «Catálogo» y el primer episodio que ya tenga
  // el catálogo (o S01E01 si el título aún no tiene fuentes propias).
  useEffect(() => {
    setProviderTab("catalog");
    setDiscoverNotice(null);
    setDownloadCandidate(null);
    setResolvingHash(null);
    if (!detail) return;
    const first = sources
      .filter((source) => source.season && source.episode)
      .sort((a, b) => (a.season ?? 0) - (b.season ?? 0) || (a.episode ?? 0) - (b.episode ?? 0))[0];
    setDiscoverSeason(first?.season ?? 1);
    setDiscoverEpisode(first?.episode ?? 1);
    // Solo al cambiar de ficha: los cambios de temporada los manda el panel.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [detail?.key]);

  if (!detail) return null;

  const activeGroup = groups.find((group) => group.id === episodeId) ?? groups[0];
  const visible = groups.length > 0 && activeGroup ? activeGroup.sources : sources;
  // El prefijo S01E04 sobra cuando ya hay un selector de episodio encima.
  const display = (source: CatalogSource): CatalogSource =>
    groups.length > 0
      ? { ...source, label: source.label.replace(/^S\d{1,2}E\d{1,3}\s*·\s*/i, "") }
      : source;

  const best = bestSource(visible);
  const progress = continueList.find((entry) => entry.key === detail.key);
  const resumeFor = (source: { season?: number; episode?: number }): number | undefined => {
    if (!progress) return undefined;
    if (progress.season && source.season && progress.season !== source.season) return undefined;
    if (progress.episode && source.episode && progress.episode !== source.episode) return undefined;
    if (progress.lastPosition > 5) return progress.lastPosition;
    if (progress.resumeRatio && progress.resumeRatio > 0.02 && progress.resumeRatio < 0.96) {
      usePlayerStore.setState({ pendingRatio: progress.resumeRatio });
    }
    return undefined;
  };
  const saved = watchlist.some((entry) => entry.key === detail.key);
  const image = detail.backdrop ?? detail.poster;
  const isCollection = detail.kind === "collection";
  const parts: CatalogItem[] = detail.parts ?? [];

  const start = (
    source: CatalogSource,
    resume?: number,
    want?: { season?: number; episode?: number },
  ) => {
    void playStream(detail, source, resume, want);
  };

  const discoverCandidates = discoverQuota.visible;
  const discoverHidden = discoverQuota.excluded + discoverQuota.overQuota;
  /**
   * Con el Modo Ahorro activo el botón grande solo ofrece lo que cabe en el
   * techo: mejor fuente en castellano ≤ límite, ligera antes que remux.
   */
  const capPick = savingActive
    ? pickAutoplay({
        catalog: sources,
        candidates: discover.report?.candidates ?? [],
        season: detail.kind === "tv" ? discoverSeason : undefined,
        episode: detail.kind === "tv" ? discoverEpisode : undefined,
        cap,
      })
    : null;

  /**
   * Resuelve el hash con el Debrid activo, igual que un magnet del catálogo:
   * el spinner sustituye al botón de play de esa fila y, si el proveedor
   * responde `NOT_CACHED` o falla el CDN, se avisa con el toast de la app sin
   * cerrar la lista (se puede elegir otra fuente al instante).
   */
  const playDiscover = async (candidate: SourceCandidate, onlyCached = true): Promise<void> => {
    if (resolvingHash) return;
    setDiscoverNotice(null);
    setDownloadCandidate(null);
    if (candidate.directUrl) {
      const source: CatalogSource = {
        id: `direct-${candidate.directUrl}`,
        label: candidate.title,
        quality: qualityOfCandidate(candidate.quality),
        hdr: hdrOfCandidate(candidate.hdr),
        audio: audioOfCandidate(candidate.audio),
        size: candidate.size,
        uri: candidate.directUrl,
        season: detail.kind === "tv" ? discoverSeason : undefined,
        episode: detail.kind === "tv" ? discoverEpisode : undefined,
      };
      start(source, resumeFor(source));
      return;
    }
    setResolvingHash(candidate.infoHash);
    try {
      const resolved = await resolveSource(candidate.infoHash, onlyCached, {
        season: detail.kind === "tv" ? discoverSeason : undefined,
        episode: detail.kind === "tv" ? discoverEpisode : undefined,
        sourceType: candidate.sourceType,
        nzbUrl: candidate.nzbUrl,
      });
      // La fuente lleva los metadatos del catálogo: así «continuar viendo» y
      // el historial guardan el título y el episodio correctos.
      const source: CatalogSource = {
        id: `discover-${candidate.infoHash}`,
        label: candidate.title,
        quality: qualityOfCandidate(candidate.quality),
        hdr: hdrOfCandidate(candidate.hdr),
        audio: audioOfCandidate(candidate.audio),
        size: candidate.size || resolved.sizeLabel,
        uri: resolved.url,
        season: detail.kind === "tv" ? discoverSeason : undefined,
        episode: detail.kind === "tv" ? discoverEpisode : undefined,
      };
      start(source, resumeFor(source));
    } catch (reason) {
      const text = errorMessage(reason, "no pude resolver la fuente");
      setDiscoverNotice(text);
      // Solo se ofrece descargar cuando el fallo es «no cacheado»: un error de
      // red o de cuenta no se arregla gastando un slot.
      if (/NOT_CACHED|no tiene ese torrent en caché|no está en caché/i.test(text)) {
        setDownloadCandidate(candidate);
      }
      useCatalogStore.getState().setNotice(text);
    } finally {
      setResolvingHash(null);
    }
  };

  const queueDiscover = async (candidate: SourceCandidate): Promise<void> => {
    if (queuedSources[candidate.infoHash]) return;
    setQueuedSources((current) => ({ ...current, [candidate.infoHash]: "Descargando..." }));
    setDiscoverNotice(null);
    try {
      const queued = await queueUncachedSource(candidate);
      setQueuedSources((current) => ({ ...current, [candidate.infoHash]: queued.label }));
    } catch (reason) {
      setQueuedSources((current) => {
        const next = { ...current };
        delete next[candidate.infoHash];
        return next;
      });
      const text = errorMessage(reason, "no pude añadir la fuente a la cola");
      setDiscoverNotice(text);
      useCatalogStore.getState().setNotice(text);
    }
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label={detail.title}
      className="fixed inset-0 z-50 flex flex-col bg-[#0b0b13] safe-top"
    >
      {/* Cabecera con backdrop */}
      <div className="relative h-36 w-full shrink-0 overflow-hidden landscape:h-[4.75rem]">
        {image ? (
          <img
            src={image}
            alt=""
            aria-hidden="true"
            draggable={false}
            className={`h-full w-full ${detail.backdrop ? "object-cover object-top" : "scale-125 object-cover blur-md"}`}
          />
        ) : (
          <div className="h-full w-full bg-[radial-gradient(circle_at_25%_15%,rgba(99,102,241,0.4),transparent_60%),radial-gradient(circle_at_75%_80%,rgba(168,85,247,0.3),transparent_55%)]" />
        )}
        <div className="absolute inset-0 bg-gradient-to-t from-[#0b0b13] via-[#0b0b13]/60 to-transparent" />

        <button
          type="button"
          onClick={closeDetail}
          aria-label="Cerrar"
          className="absolute left-4 top-4 grid h-9 w-9 place-items-center rounded-full border border-white/15 bg-black/50 text-white/80 backdrop-blur-md transition active:bg-red-600"
        >
          <CloseIcon className="h-4 w-4" />
        </button>
      </div>

      {/* Ficha */}
      <div className="relative shrink-0 px-5">
        <div className="-mt-14 flex items-end gap-3 landscape:-mt-8 landscape:gap-2.5">
          <div className="relative aspect-[2/3] w-[78px] shrink-0 overflow-hidden rounded-xl border border-white/15 bg-white/5 shadow-[0_18px_40px_rgba(0,0,0,0.7)] landscape:w-12">
            {detail.poster ? (
              <img src={detail.poster} alt={detail.title} draggable={false} className="h-full w-full object-cover" />
            ) : (
              <div className="grid h-full w-full place-items-center bg-white/[0.04] text-lg font-black text-white/20">
                {detail.title.slice(0, 2).toUpperCase()}
              </div>
            )}
          </div>

          <div className="min-w-0 flex-1 pb-1">
            <h2 className="text-balance text-[19px] font-bold leading-tight tracking-tight text-white landscape:text-[16px]">
              {detail.title}
            </h2>
            <div className="mt-1.5 flex flex-wrap items-center gap-x-2.5 gap-y-1 text-[11px] text-white/50">
              {detail.rating > 0 && (
                <span className="flex items-center gap-1 font-semibold text-white/85">
                  <StarIcon className="h-3 w-3 text-amber-400" />
                  {detail.rating.toFixed(1)}
                </span>
              )}
              {detail.year && <span>{detail.year}</span>}
              {runtime ? <span>{formatRuntime(runtime)}</span> : null}
              {detail.kind === "tv" && <span>Serie</span>}
              {isCollection && parts.length > 0 && <span>{parts.length} películas</span>}
              {sources.length > 0 && (
                <span className="flex items-center gap-1 text-emerald-300/80">
                  <BoltIcon className="h-2.5 w-2.5" />
                  {sources.length} fuentes
                </span>
              )}
            </div>
          </div>
        </div>
      </div>

      {/* Cuerpo */}
      <div
        className="no-scrollbar min-h-0 flex-1 overflow-y-auto px-4 pt-2 landscape:px-5 landscape:pt-1.5"
        style={{ paddingBottom: "calc(var(--inset-bottom, 0px) + 2rem)" }}
      >
        {detail.overview && (
          <div className="max-w-[52rem]">
            <p
              className={`text-[12.5px] leading-relaxed text-white/55 ${
                synopsisOpen ? "" : "line-clamp-3 landscape:line-clamp-1"
              }`}
            >
              {detail.overview}
            </p>
            {detail.overview.length > 120 && (
              <button
                type="button"
                onClick={() => setSynopsisOpen((open) => !open)}
                className="mt-1 text-[11px] font-medium text-indigo-200/80"
              >
                {synopsisOpen ? "Ocultar sinopsis" : "Ver sinopsis"}
              </button>
            )}
          </div>
        )}

        <div className="mt-3 flex flex-wrap items-center gap-2 landscape:mt-2">
          {(firstEpisode?.source ?? best) && !isCollection && (
            <button
              type="button"
              title={savingActive ? (dataSaverReason(playerPrefs) ?? undefined) : undefined}
              onClick={() => {
                if (savingActive) {
                  if (capPick?.kind === "catalog") {
                    start(capPick.source, resumeFor(capPick.source));
                    return;
                  }
                  if (capPick?.kind === "remote") {
                    void playDiscover(capPick.candidate);
                    return;
                  }
                  setDiscoverNotice(
                    `No hay ninguna fuente en castellano de ${cap} o menos. Elige una de la lista o sube el límite en Ajustes → Reproducción.`,
                  );
                  return;
                }
                if (autoplay) {
                  const hit = pickAutoplay({
                    catalog: sources,
                    candidates: discover.report?.candidates ?? [],
                    season: detail.kind === "tv" ? discoverSeason : undefined,
                    episode: detail.kind === "tv" ? discoverEpisode : undefined,
                  });
                  if (hit?.kind === "catalog") {
                    start(hit.source, resumeFor(hit.source));
                    return;
                  }
                  if (hit?.kind === "remote") {
                    void playDiscover(hit.candidate);
                    return;
                  }
                  setDiscoverNotice(
                    "No hay castellano en caché (1080p o 2160p). Elige una fuente de la lista.",
                  );
                  return;
                }
                start(
                  (firstEpisode?.source ?? best)!,
                  firstEpisode || !best ? undefined : resumeFor(best),
                  firstEpisode ? { season: firstEpisode.season, episode: firstEpisode.episode } : undefined,
                );
              }}
              className="flex h-10 items-center gap-2 rounded-full bg-gradient-to-r from-indigo-500 to-purple-600 px-5 text-[12.5px] font-semibold text-white shadow-[0_8px_24px_rgba(99,102,241,0.4)] transition hover:brightness-110 active:scale-[0.98]"
            >
              <PlayIcon className="h-3.5 w-3.5" />
              {savingActive
                ? `Reproducir · ${cap} (Ahorro)`
                : firstEpisode
                  ? `Reproducir · T${firstEpisode.season} E${firstEpisode.episode}`
                  : progress
                    ? `Reanudar en ${formatTime(progress.lastPosition)}`
                    : `Reproducir · ${best?.quality ?? ""}`}
            </button>
          )}
          {!isCollection && (
            <button
              type="button"
              aria-pressed={autoplay}
              onClick={() =>
                void patchSettings({ player: { ...useSettingsStore.getState().settings.player, autoplayBestEs: !autoplay } })
              }
              className={`flex h-10 items-center rounded-full border px-4 text-[12px] transition ${
                autoplay
                  ? "border-emerald-400/40 bg-emerald-500/15 text-emerald-100"
                  : "border-white/10 bg-white/5 text-white/65 active:bg-white/10"
              }`}
            >
              Rápida
            </button>
          )}
          {!isCollection && (
            <button
              type="button"
              onClick={() => {
                closeDetail();
                setInputOpen(true);
              }}
              className="flex h-10 items-center gap-1.5 rounded-full border border-white/10 bg-white/5 px-4 text-[12px] text-white/65 transition active:bg-white/10 active:text-white"
            >
              Abrir otra fuente
            </button>
          )}
          <button
            type="button"
            onClick={() => toggleWatchlist(detail)}
            className={`flex h-10 items-center gap-1.5 rounded-full border px-4 text-[12px] transition ${
              saved
                ? "border-indigo-400/40 bg-indigo-500/20 text-indigo-100"
                : "border-white/10 bg-white/5 text-white/65 active:bg-white/10 active:text-white"
            }`}
          >
            {saved ? <CheckIcon className="h-3.5 w-3.5" /> : <PlusIcon className="h-3.5 w-3.5" />}
            {saved ? "En Mi Lista" : "Mi Lista"}
          </button>
        </div>

        {!isCollection && (
          <div className="mt-4 flex items-center gap-1.5">
            <button
              type="button"
              onClick={() => setProviderTab("catalog")}
              className={`flex h-7 items-center gap-1.5 rounded-full border px-3 text-[10.5px] font-medium transition ${
                providerTab === "catalog"
                  ? "border-indigo-400/40 bg-indigo-500/20 text-indigo-100"
                  : "border-white/10 bg-white/[0.04] text-white/55 hover:bg-white/10 hover:text-white/85"
              }`}
            >
              Catálogo
              <span className="font-mono text-[9px] text-white/35">{sources.length}</span>
            </button>
            <button
              type="button"
              onClick={() => setProviderTab("discover")}
              className={`flex h-7 items-center gap-1.5 rounded-full border px-3 text-[10.5px] font-medium transition ${
                providerTab === "discover"
                  ? "border-indigo-400/40 bg-indigo-500/20 text-indigo-100"
                  : "border-white/10 bg-white/[0.04] text-white/55 hover:bg-white/10 hover:text-white/85"
              }`}
            >
              <DatabaseIcon className="h-2.5 w-2.5" />
              Buscar fuentes
              <span className="font-mono text-[9px] text-white/35">
                {discover.loading ? "…" : discoverCandidates.length}
              </span>
            </button>
          </div>
        )}

        {providerTab === "discover" ? (
          <DiscoverSources
            report={discover.report}
            candidates={discoverCandidates}
            hidden={discoverHidden}
            loading={discover.loading}
            error={
              discover.error ??
              (discoverEnabled
                ? null
                : "Conecta TMDB y un servicio Debrid en Ajustes → Servicios para buscar fuentes.")
            }
            notice={discoverNotice}
            canDownload={downloadCandidate !== null}
            onDownload={() => {
              if (downloadCandidate) void playDiscover(downloadCandidate, false);
            }}
            onReload={() => {
              if (torboxReady && tauriAvailable()) {
                void listAccountHashes(true).then(setAccountHashes);
              }
              discover.reload();
            }}
            season={discoverSeason}
            episode={discoverEpisode}
            seasons={discoverSeasons}
            onPickEpisode={(number, chapter) => {
              setDiscoverSeason(number);
              setDiscoverEpisode(chapter);
              setDownloadCandidate(null);
              setDiscoverNotice(null);
            }}
            resolvingHash={resolvingHash}
            queueLabel={(hash) => queuedSources[hash] ?? null}
            onPlay={(candidate) => void playDiscover(candidate)}
            onQueue={(candidate) => void queueDiscover(candidate)}
            onOpenSettings={() => {
              closeDetail();
              openSettings("services");
            }}
            provider={activeProvider ? providerName(activeProvider) : null}
            cacheKnown={torboxReady}
          />
        ) : isCollection ? (
          <div className="mt-5">
            <div className="mb-2 flex items-center justify-between">
              <h3 className="text-[10px] font-semibold uppercase tracking-[0.18em] text-white/45">
                Películas de la saga
              </h3>
              <span className="font-mono text-[10px] text-white/30">{parts.length}</span>
            </div>
            <div className="flex flex-col gap-1">
              {parts.map((part) => (
                <button
                  key={part.key}
                  type="button"
                  onClick={() => openDetail(part)}
                  className="flex items-center gap-3 rounded-lg border border-transparent px-2 py-1.5 text-left transition active:border-white/10 active:bg-white/5"
                >
                  <span className="relative aspect-[2/3] w-9 shrink-0 overflow-hidden rounded-md border border-white/10 bg-white/5">
                    {part.poster ? (
                      <img src={part.poster} alt="" draggable={false} className="h-full w-full object-cover" />
                    ) : null}
                  </span>
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-[12.5px] text-white/80">{part.title}</span>
                    <span className="block text-[10.5px] text-white/35">
                      {[part.year, part.rating > 0 ? `★ ${part.rating.toFixed(1)}` : ""].filter(Boolean).join(" · ")}
                    </span>
                  </span>
                  <ChevronRightIcon className="h-3.5 w-3.5 shrink-0 text-white/25" />
                </button>
              ))}
            </div>
          </div>
        ) : detail.kind === "tv" && (seasonNumbers.length > 0 || sources.some(isSeasonPack)) ? (
          <>
            <SeasonBrowser
              item={detail}
              sources={sources}
              onPlay={(source, number, episode) =>
                start(source, undefined, { season: number, episode })
              }
            />
            {extras.length > 0 && (
              <div className="mt-5">
                <h3 className="mb-2 text-[10px] font-semibold uppercase tracking-[0.18em] text-white/45">
                  Otras fuentes
                </h3>
                <div className="flex flex-col gap-1.5">
                  {extras.map((source) => (
                    <SourceRow
                      key={source.id}
                      source={display(source)}
                      onPlay={() => start(source)}
                    />
                  ))}
                </div>
              </div>
            )}
          </>
        ) : (
          <div className="mt-5">
            <div className="mb-2 flex items-center justify-between">
              <h3 className="text-[10px] font-semibold uppercase tracking-[0.18em] text-white/45">
                {groups.length > 0 ? "Capítulos" : "Fuentes disponibles"}
              </h3>
              <span className="font-mono text-[10px] text-white/30">
                {groups.length > 0
                  ? `${visible.length}/${sources.length}`
                  : sources.length}
              </span>
            </div>

            {groups.length > 1 && (
              <div className="no-scrollbar -mx-1 mb-3 flex gap-1.5 overflow-x-auto px-1 pb-1">
                {groups.map((group) => {
                  const active = group.id === activeGroup?.id;
                  return (
                    <button
                      key={group.id}
                      type="button"
                      onClick={() => setEpisodeId(group.id)}
                      className={`flex h-7 shrink-0 items-center gap-1.5 rounded-full border px-2.5 text-[10.5px] font-medium transition ${
                        active
                          ? "border-indigo-400/40 bg-indigo-500/20 text-indigo-100"
                          : "border-white/10 bg-white/[0.04] text-white/55 active:bg-white/10"
                      }`}
                    >
                      {group.label}
                      <span className="font-mono text-[9px] text-white/35">{group.sources.length}</span>
                    </button>
                  );
                })}
              </div>
            )}

            {sources.length === 0 ? (
              <div className="rounded-xl border border-dashed border-white/10 bg-white/[0.02] px-4 py-6 text-center">
                <p className="text-[12.5px] text-white/55">Este título aún no tiene fuentes en tu catálogo.</p>
                <p className="mt-1 text-[11px] text-white/30">
                  Añádelas en <span className="font-mono text-white/45">src/data/catalogSources.ts</span> o carga tu
                  catálogo JSON desde Mi Lista.
                </p>
                <button
                  type="button"
                  onClick={() => {
                    closeDetail();
                    setInputOpen(true);
                  }}
                  className="mt-3 inline-flex h-9 items-center gap-1.5 rounded-full border border-indigo-400/30 bg-indigo-500/15 px-4 text-[11.5px] font-medium text-indigo-100 transition active:bg-indigo-500/25"
                >
                  <BoltIcon className="h-3 w-3" />
                  Abrir URL / Magnet
                </button>
              </div>
            ) : (
              <div className="flex flex-col gap-1.5">
                {visible.map((source) => (
                  <SourceRow
                    key={source.id}
                    source={display(source)}
                    onPlay={() => start(source, resumeFor(source))}
                  />
                ))}
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
