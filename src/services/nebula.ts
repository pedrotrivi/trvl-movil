import { invoke } from "@tauri-apps/api/core";

export interface NebulaSyncSummary {
  updated: boolean;
  movies: number;
  series: number;
  links: number;
  message: string;
}

export interface NebulaResolved {
  url: string;
  filename?: string | null;
}

export const isNebulaRef = (value: string): boolean => value.trim().toLowerCase().startsWith("nebula://");

export const refreshNebulaCatalog = (): Promise<NebulaSyncSummary> =>
  invoke<NebulaSyncSummary>("nebula_refresh_catalog");

export const nebulaTitleSources = (tmdbId: number): Promise<string> =>
  invoke<string>("nebula_title_sources", { tmdbId });

export const resolveNebulaUri = (uri: string): Promise<NebulaResolved> =>
  invoke<NebulaResolved>("nebula_resolve_uri", { uri });
