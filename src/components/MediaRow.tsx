import type { CatalogItem } from "../services/tmdb";
import { MediaCard } from "./MediaCard";

interface MediaRowProps {
  title: string;
  subtitle?: string;
  items: CatalogItem[];
  /** Progreso por clave de item, para la fila de “continuar viendo”. */
  progressOf?: (item: CatalogItem) => number | undefined;
  onOpen?: (item: CatalogItem) => void;
}

export function MediaRow({ title, subtitle, items, progressOf, onOpen }: MediaRowProps) {
  if (items.length === 0) return null;

  return (
    <section className="space-y-2.5">
      <div className="px-4">
        <h2 className="flex items-center gap-2 text-[15px] font-semibold tracking-tight text-white">
          <span className="h-3.5 w-[3px] rounded-full bg-gradient-to-b from-indigo-400 to-purple-500" />
          {title}
        </h2>
        {subtitle && <p className="mt-0.5 truncate pl-[11px] text-[11.5px] text-white/35">{subtitle}</p>}
      </div>

      <div className="no-scrollbar flex gap-3 overflow-x-auto px-4 pb-3 pt-1">
        {items.map((item) => (
          <MediaCard
            key={item.key}
            item={item}
            progress={progressOf?.(item)}
            onOpen={onOpen ? () => onOpen(item) : undefined}
            className="w-[112px] shrink-0 sm:w-[128px]"
          />
        ))}
      </div>
    </section>
  );
}
