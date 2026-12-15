/**
 * Traducción de un candidato de discover a una fuente del catálogo.
 *
 * El OSD y la ficha necesitan lo mismo (calidad, HDR, audio, episodio), así que
 * el mapeo vive aquí en vez de duplicarse en cada componente.
 */

import type { CatalogSource } from "../data/catalogSources";
import type { SourceCandidate } from "../services/discover";

export const qualityOfCandidate = (quality: string): CatalogSource["quality"] => {
  const text = quality.toLowerCase();
  if (text.includes("2160") || text.includes("4k")) return "2160p";
  if (text.includes("1080")) return "1080p";
  if (text.includes("720")) return "720p";
  return "SD";
};

/** Idioma que detectó el ranking del backend (`ES`/`LAT`/`MULTI`/`VO`). */
export const audioOfCandidate = (audio: string): CatalogSource["audio"] => {
  switch (audio) {
    case "ES":
      return "Castellano 5.1";
    case "LAT":
      return "Latino 5.1";
    case "MULTI":
      return "Multi";
    case "Dual":
      return "Dual";
    default:
      return "VO";
  }
};

/** HDR que publica el backend (`hdr` es la lista de etiquetas del release). */
export const hdrOfCandidate = (hdr: readonly string[] | undefined): CatalogSource["hdr"] => {
  if (hdr?.some((tag) => /dolby.?vision/i.test(tag))) return "Dolby Vision";
  if (hdr?.some((tag) => /hdr10/i.test(tag))) return "HDR10";
  return "SDR";
};

/**
 * Fuente reproducible a partir de un candidato ya resuelto (URL directa o
 * enlace del proveedor). `size` cae en el del candidato si el proveedor no lo
 * devuelve.
 */
export function sourceOfCandidate(
  candidate: SourceCandidate,
  url: string,
  options: { season?: number; episode?: number; size?: string; idPrefix?: string } = {},
): CatalogSource {
  return {
    id: `${options.idPrefix ?? "discover"}-${candidate.infoHash || url}`,
    label: candidate.title,
    quality: qualityOfCandidate(candidate.quality),
    hdr: hdrOfCandidate(candidate.hdr),
    audio: audioOfCandidate(candidate.audio),
    size: candidate.size || options.size || "—",
    uri: url,
    season: options.season,
    episode: options.episode,
  };
}
