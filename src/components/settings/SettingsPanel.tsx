import { useEffect, type ReactElement } from "react";
import { SECRET_IDS, useSettingsStore, type SettingsSection } from "../../store/settingsStore";
import {
  AlertIcon,
  CheckIcon,
  DatabaseIcon,
  InfoIcon,
  KeyIcon,
  LayersIcon,
  PlayIcon,
  SettingsIcon,
  ShieldIcon,
} from "../Icons";
import { AboutSection, CatalogSection, DataSection, PlaybackSection, ServicesSection } from "./sections";

const NAV: Array<{ id: SettingsSection; label: string; icon: typeof KeyIcon }> = [
  { id: "services", label: "Servicios", icon: KeyIcon },
  { id: "playback", label: "Reproducción", icon: PlayIcon },
  { id: "catalog", label: "Catálogo", icon: LayersIcon },
  { id: "data", label: "Datos", icon: DatabaseIcon },
  { id: "about", label: "Acerca de", icon: InfoIcon },
];

const SECTIONS: Record<SettingsSection, () => ReactElement> = {
  services: ServicesSection,
  playback: PlaybackSection,
  catalog: CatalogSection,
  data: DataSection,
  about: AboutSection,
};

export function SettingsPanel() {
  const open = useSettingsStore((state) => state.open);
  const section = useSettingsStore((state) => state.section);
  const setOpen = useSettingsStore((state) => state.setOpen);
  const setSection = useSettingsStore((state) => state.setSection);
  const error = useSettingsStore((state) => state.error);
  const notice = useSettingsStore((state) => state.notice);
  const setNotice = useSettingsStore((state) => state.setNotice);
  const secrets = useSettingsStore((state) => state.secrets);

  useEffect(() => {
    if (!notice) return;
    const timer = window.setTimeout(() => setNotice(null), 4200);
    return () => window.clearTimeout(timer);
  }, [notice, setNotice]);

  if (!open) return null;

  const Section = SECTIONS[section];
  const connected = Object.values(secrets).filter((status) => status.configured).length;

  return (
    <div className="fixed inset-0 z-[60] flex flex-col bg-[#09090f] safe-top safe-bottom">
      {/* Cabecera */}
      <header className="flex shrink-0 items-center gap-3 border-b border-white/5 bg-[#09090f]/95 px-4 pb-2 pt-2 backdrop-blur-xl">
        <div className="grid h-9 w-9 place-items-center rounded-xl border border-white/10 bg-white/[0.04] text-indigo-200">
          <SettingsIcon className="h-4 w-4" />
        </div>
        <div className="leading-tight">
          <p className="text-[13px] font-semibold tracking-tight text-white">Ajustes</p>
          <p className="text-[9.5px] uppercase tracking-[0.18em] text-white/30">
            Solo en este dispositivo · {connected}/{SECRET_IDS.length} conectados
          </p>
        </div>

        <button
          type="button"
          onClick={() => setOpen(false)}
          className="ml-auto flex h-9 shrink-0 items-center gap-1.5 rounded-full border border-white/10 bg-white/[0.05] px-3.5 text-[11.5px] font-medium text-white/75 transition active:border-indigo-400/40 active:bg-indigo-500/15 active:text-white"
        >
          Volver
        </button>
      </header>

      {/* Navegación superior (desplazable) */}
      <nav className="no-scrollbar flex shrink-0 gap-1 overflow-x-auto border-b border-white/5 bg-white/[0.012] px-3 py-2">
        {NAV.map((item) => {
          const active = section === item.id;
          const Icon = item.icon;
          return (
            <button
              key={item.id}
              type="button"
              onClick={() => setSection(item.id)}
              aria-current={active ? "page" : undefined}
              className={`flex h-9 shrink-0 items-center gap-2 rounded-lg px-3 text-[12px] font-medium transition ${
                active
                  ? "bg-gradient-to-r from-indigo-500/20 to-purple-500/10 text-white shadow-[inset_0_0_0_1px_rgba(129,140,248,0.25)]"
                  : "text-white/45 active:bg-white/5 active:text-white/80"
              }`}
            >
              <Icon className={`h-3.5 w-3.5 ${active ? "text-indigo-300" : "text-white/35"}`} />
              {item.label}
            </button>
          );
        })}
      </nav>

      {/* Contenido */}
      <div className="no-scrollbar min-h-0 flex-1 overflow-y-auto px-4 py-6">
        <div className="mx-auto w-full max-w-[42rem]">
          {(error || notice) && (
            <div
              className={`mb-5 flex items-start gap-2 rounded-xl border px-3.5 py-2.5 text-[11.5px] ${
                error
                  ? "border-red-400/25 bg-red-950/40 text-red-200"
                  : "border-emerald-400/20 bg-emerald-500/[0.07] text-emerald-200"
              }`}
            >
              {error ? (
                <AlertIcon className="mt-px h-3.5 w-3.5 shrink-0" />
              ) : (
                <CheckIcon className="mt-px h-3.5 w-3.5 shrink-0" />
              )}
              {error ?? notice}
            </div>
          )}

          <Section />

          <div className="mt-6 rounded-xl border border-white/[0.07] bg-white/[0.02] p-3">
            <p className="flex items-center gap-1.5 text-[10px] font-semibold uppercase tracking-[0.12em] text-white/35">
              <ShieldIcon className="h-3 w-3 text-emerald-300/70" />
              Privado
            </p>
            <p className="mt-1.5 text-[10.5px] leading-relaxed text-white/30">
              Las claves se guardan en el almacenamiento privado de Android, solo en este dispositivo. No viajan en
              el instalador ni a otros equipos.
            </p>
          </div>
        </div>
      </div>
    </div>
  );
}
