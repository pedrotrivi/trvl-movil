import { useEffect, useMemo, useState } from "react";
import type { ReactNode } from "react";
import type { CatalogItem } from "../services/tmdb";
import { searchTitles } from "../services/tmdb";
import { continueFraction, itemOfContinue, itemOfSaved, useCatalogStore } from "../store/catalogStore";
import { usePlayerStore } from "../store/playerStore";
import { sourcesFor } from "../data/catalogSources";
import { BrowseView } from "./BrowseView";
import { HeroBanner } from "./HeroBanner";
import { HomeNavbar } from "./HomeNavbar";
import { ClockIcon, CloseIcon, LayersIcon, LinkIcon, SearchIcon, StarIcon } from "./Icons";
import { MediaCard } from "./MediaCard";
import { MediaDetailModal } from "./MediaDetailModal";
import { PersonFilmography } from "./PersonFilmography";
import { MediaRow } from "./MediaRow";

function useSearch(query: string) {
  const [state, setState] = useState<{ loading: boolean; items: CatalogItem[]; error: string | null }>({
    loading: false,
    items: [],
    error: null,
  });

  useEffect(() => {
    const term = query.trim();
    if (term.length < 1) {
      setState({ loading: false, items: [], error: null });
      return;
    }
    let cancelled = false;
    setState({ loading: true, items: [], error: null });

    const timer = window.setTimeout(() => {
      searchTitles(term)
        .then((items) => {
          if (!cancelled) setState({ loading: false, items, error: null });
        })
        .catch((error: unknown) => {
          if (!cancelled) {
            setState({
              loading: false,
              items: [],
              error: error instanceof Error ? error.message : "no pude buscar en TMDB",
            });
          }
        });
    }, 300);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [query]);

  return state;
}

function CardGrid({
  items,
  progressOf,
  onOpen,
}: {
  items: CatalogItem[];
  progressOf?: (item: CatalogItem) => number | undefined;
  onOpen?: (item: CatalogItem) => void;
}) {
  return (
    <div className="grid grid-cols-3 gap-x-3 gap-y-5 px-4 sm:grid-cols-4">
      {items.map((item) => (
        <MediaCard
          key={item.key}
          item={item}
          progress={progressOf?.(item)}
          onOpen={onOpen ? () => onOpen(item) : undefined}
          className="w-full"
        />
      ))}
    </div>
  );
}

function SkeletonRows() {
  return (
    <div className="space-y-8 px-4 py-8">
      {[0, 1, 2].map((row) => (
        <div key={row} className="space-y-3">
          <div className="h-3.5 w-40 animate-pulse rounded-full bg-white/[0.06]" />
          <div className="flex gap-3 overflow-hidden">
            {Array.from({ length: 4 }).map((_, index) => (
              <div
                key={index}
                className="aspect-[2/3] w-[112px] shrink-0 animate-pulse rounded-xl border border-white/5 bg-white/[0.035] sm:w-[128px]"
                style={{ animationDelay: `${(index % 4) * 90}ms` }}
              />
            ))}
          </div>
        </div>
      ))}
    </div>
  );
}

function EmptyState({ icon, title, hint }: { icon: ReactNode; title: string; hint: string }) {
  return (
    <div className="mx-4 mt-6 flex flex-col items-center justify-center rounded-2xl border border-dashed border-white/10 bg-white/[0.02] px-6 py-12 text-center">
      <div className="mb-3 grid h-12 w-12 place-items-center rounded-full border border-white/10 bg-white/5 text-white/35">
        {icon}
      </div>
      <p className="text-[13.5px] font-medium text-white/70">{title}</p>
      <p className="mt-1 max-w-md text-[11.5px] leading-relaxed text-white/35">{hint}</p>
    </div>
  );
}

function SearchResults({ query }: { query: string }) {
  const { loading, items, error } = useSearch(query);

  return (
    <div className="py-6">
      <div className="mb-5 flex items-baseline gap-3 px-4">
        <h2 className="text-[15px] font-semibold text-white">Resultados para “{query.trim()}”</h2>
        {!loading && !error && <span className="font-mono text-[11px] text-white/35">{items.length}</span>}
      </div>

      {loading && (
        <div className="grid grid-cols-3 gap-x-3 gap-y-5 px-4 sm:grid-cols-4">
          {Array.from({ length: 9 }).map((_, index) => (
            <div
              key={index}
              className="aspect-[2/3] w-full animate-pulse rounded-xl border border-white/5 bg-white/[0.035]"
            />
          ))}
        </div>
      )}

      {!loading && error && (
        <EmptyState icon={<SearchIcon className="h-5 w-5" />} title="La búsqueda falló" hint={error} />
      )}

      {!loading && !error && items.length === 0 && (
        <EmptyState
          icon={<SearchIcon className="h-5 w-5" />}
          title="Sin coincidencias"
          hint="Prueba con el título original o revisa que la key de TMDB esté configurada en Ajustes."
        />
      )}

      {!loading && items.length > 0 && <CardGrid items={items} />}
    </div>
  );
}

function CatalogLoader() {
  const status = useCatalogStore((state) => state.catalogStatus);
  const catalogUrl = useCatalogStore((state) => state.catalogUrl);
  const loadCatalogSource = useCatalogStore((state) => state.loadCatalogSource);
  const [draft, setDraft] = useState(catalogUrl);

  return (
    <section className="mx-4 rounded-2xl border border-white/10 bg-white/[0.025] p-4">
      <div className="flex items-center gap-2">
        <LinkIcon className="h-4 w-4 text-indigo-300" />
        <h3 className="text-[12.5px] font-semibold text-white/85">Cargar catálogo JSON</h3>
      </div>
      <p className="mt-1 text-[11px] leading-relaxed text-white/35">
        Acepta una URL <span className="font-mono text-white/50">https://…/catalog.json</span>. Las entradas se indexan
        por <span className="font-mono text-white/50">tmdbId</span> y se fusionan con el catálogo integrado. Si el
        catálogo es privado (Supabase), añádelo en{" "}
        <span className="font-mono text-white/50">Ajustes → Catálogo</span> con su API key y token.
      </p>
      <div className="mt-3 flex gap-2">
        <input
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
          placeholder="https://…/catalog.json"
          spellCheck={false}
          className="h-9 min-w-0 flex-1 rounded-lg border border-white/10 bg-black/40 px-3 font-mono text-[11.5px] text-white outline-none transition placeholder:text-white/25 focus:border-indigo-400/50 focus:ring-2 focus:ring-indigo-500/15"
        />
        <button
          type="button"
          disabled={!draft.trim()}
          onClick={() => void loadCatalogSource(draft)}
          className="h-9 shrink-0 rounded-lg bg-gradient-to-r from-indigo-500 to-purple-600 px-4 text-[11.5px] font-semibold text-white transition hover:brightness-110 disabled:opacity-40"
        >
          Cargar
        </button>
      </div>
      {status && <p className="mt-2 font-mono text-[10.5px] text-white/40">{status}</p>}
    </section>
  );
}

function openContinue(item: CatalogItem) {
  const entry = useCatalogStore.getState().continueList.find((row) => row.key === item.key);
  useCatalogStore.getState().openDetail(entry ? itemOfSaved(entry) : item);
}

function WatchlistView() {
  const continueList = useCatalogStore((state) => state.continueList);
  const watchlist = useCatalogStore((state) => state.watchlist);

  const progressOf = (item: CatalogItem) => {
    const entry = continueList.find((row) => row.key === item.key);
    return continueFraction(entry);
  };

  return (
    <div className="space-y-8 py-6 pb-16">
      <section className="space-y-3">
        <div className="flex items-end justify-between px-4">
          <div>
            <h2 className="flex items-center gap-2 text-[15px] font-semibold tracking-tight text-white">
              <span className="h-3.5 w-[3px] rounded-full bg-gradient-to-b from-indigo-400 to-purple-500" />
              Continuar viendo
            </h2>
            <p className="mt-0.5 pl-[11px] text-[11.5px] text-white/35">
              Se guarda automáticamente mientras reproduces
            </p>
          </div>
          <span className="font-mono text-[10.5px] text-white/30">{continueList.length}</span>
        </div>
        {continueList.length === 0 ? (
          <EmptyState
            icon={<ClockIcon className="h-5 w-5" />}
            title="Nada a medias"
            hint="Cuando reproduzcas algo, aquí aparecerá con su progreso para que puedas retomarlo."
          />
        ) : (
          <CardGrid items={continueList.map(itemOfContinue)} progressOf={progressOf} onOpen={openContinue} />
        )}
      </section>

      <section className="space-y-3">
        <div className="flex items-end justify-between px-4">
          <div>
            <h2 className="flex items-center gap-2 text-[15px] font-semibold tracking-tight text-white">
              <span className="h-3.5 w-[3px] rounded-full bg-gradient-to-b from-indigo-400 to-purple-500" />
              Mi Lista
            </h2>
            <p className="mt-0.5 pl-[11px] text-[11.5px] text-white/35">Títulos guardados con el botón +</p>
          </div>
          <span className="font-mono text-[10.5px] text-white/30">{watchlist.length}</span>
        </div>
        {watchlist.length === 0 ? (
          <EmptyState
            icon={<StarIcon className="h-5 w-5" />}
            title="Tu lista está vacía"
            hint="Pulsa “Mi Lista” en cualquier ficha o en el hero para guardarla aquí."
          />
        ) : (
          <CardGrid items={watchlist.map(itemOfSaved)} />
        )}
      </section>

      <CatalogLoader />
    </div>
  );
}

function HomeToast() {
  const notice = useCatalogStore((state) => state.notice);
  const setNotice = useCatalogStore((state) => state.setNotice);
  const error = usePlayerStore((state) => state.error);
  const setError = usePlayerStore((state) => state.setError);

  const message = error ?? notice;

  useEffect(() => {
    if (!message) return;
    const timer = window.setTimeout(() => {
      setError(null);
      setNotice(null);
    }, 8000);
    return () => window.clearTimeout(timer);
  }, [message, setError, setNotice]);

  if (!message) return null;

  const dismiss = () => {
    setError(null);
    setNotice(null);
  };

  return (
    <div
      className="pointer-events-none absolute inset-x-0 bottom-0 z-40 flex justify-center px-4"
      style={{ paddingBottom: "calc(var(--inset-bottom, 0px) + 1.5rem)" }}
    >
      <div
        className={`pointer-events-auto flex w-full max-w-2xl items-start gap-3 rounded-xl border px-4 py-2.5 text-[11.5px] shadow-[0_18px_50px_rgba(0,0,0,0.6)] backdrop-blur-xl ${
          error
            ? "border-red-400/25 bg-red-950/85 text-red-100"
            : "border-indigo-400/25 bg-[#0d0d16]/90 text-white/75"
        }`}
      >
        <span className="flex-1 leading-relaxed">{message}</span>
        <button
          type="button"
          onClick={dismiss}
          aria-label="Cerrar aviso"
          className="mt-0.5 grid h-5 w-5 shrink-0 place-items-center rounded text-white/45 transition hover:bg-white/10 hover:text-white"
        >
          <CloseIcon className="h-3 w-3" />
        </button>
      </div>
    </div>
  );
}

export function HomeView() {
  const rows = useCatalogStore((state) => state.rows);
  const loadingRows = useCatalogStore((state) => state.loadingRows);
  const tab = useCatalogStore((state) => state.tab);
  const query = useCatalogStore((state) => state.query);
  const continueList = useCatalogStore((state) => state.continueList);
  const catalog = useCatalogStore((state) => state.catalog);
  const openDetail = useCatalogStore((state) => state.openDetail);

  const visibleRows = useMemo(() => {
    if (tab === "collections") return rows.filter((row) => row.key === "collections");
    return rows;
  }, [rows, tab]);
  const importedSeries = rows.find((row) => row.key === "imported-tv");
  const importedMovies = rows.find((row) => row.key === "imported-movie");

  const heroItem = useMemo(() => {
    // Mejor un título que el usuario pueda reproducir ya; si no, el más vistoso.
    const playable = rows
      .flatMap((row) => row.items)
      .find((item) => item.kind !== "collection" && sourcesFor(item.tmdbId, catalog).length > 0);
    if (playable) return playable;
    const trending = rows.find((row) => row.key === "trending")?.items ?? [];
    return trending.find((item) => item.backdrop) ?? trending[0] ?? rows[0]?.items[0] ?? null;
  }, [rows, catalog]);

  const continueItems = useMemo(() => continueList.map(itemOfContinue), [continueList]);
  const progressOf = (item: CatalogItem) => {
    const entry = continueList.find((row) => row.key === item.key);
    return continueFraction(entry);
  };

  const searching = query.trim().length > 0;

  return (
    <div className="absolute inset-0 z-10 flex flex-col bg-[#09090f] text-white">
      <HomeNavbar />

      <div className="home-scroll relative min-h-0 flex-1 overflow-y-auto overflow-x-hidden">
        {searching ? (
          <SearchResults query={query} />
        ) : tab === "watchlist" ? (
          <WatchlistView />
        ) : tab === "movies" || tab === "series" ? (
          <BrowseView
            key={tab}
            kind={tab === "series" ? "tv" : "movie"}
            imported={tab === "series" ? importedSeries : importedMovies}
          />
        ) : (
          <>
            {tab === "home" && <HeroBanner item={heroItem} />}

            {loadingRows && rows.length === 0 ? (
              <SkeletonRows />
            ) : (
              <div className={`space-y-8 pb-16 ${tab === "home" ? "-mt-5" : "pt-6"}`}>
                {tab === "home" && continueItems.length > 0 && (
                  <MediaRow
                    title="Continuar viendo"
                    subtitle="Retoma donde lo dejaste"
                    items={continueItems}
                    progressOf={progressOf}
                    onOpen={openContinue}
                  />
                )}

                {visibleRows.map((row) => (
                  <MediaRow
                    key={row.key}
                    title={row.title}
                    subtitle={row.subtitle}
                    items={row.items}
                    onOpen={openDetail}
                  />
                ))}

                {visibleRows.length === 0 && (
                  <EmptyState
                    icon={<LayersIcon className="h-5 w-5" />}
                    title="Esta sección está vacía"
                    hint="Vuelve a Inicio o carga tu catálogo JSON desde Mi Lista para añadir títulos."
                  />
                )}
              </div>
            )}
          </>
        )}
      </div>

      <MediaDetailModal />
      <PersonFilmography />
      <HomeToast />
    </div>
  );
}
