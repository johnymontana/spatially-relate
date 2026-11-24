/** The cadastral parcels tour on the pdx store: Metro RLIS taxlots imported
 * from a projected shapefile — NAD83 Oregon Statewide Lambert reprojected to
 * WGS 84 on the way in, keyed by TLID. */

import type { Tour } from "../tours";

export const pdxParcelsTour: Tour = {
  id: "pdx-parcels",
  store: "pdx",
  title: "Cadastral parcels, in the same store",
  summary:
    "Downtown Multnomah County taxlots, imported from an Esri shapefile in " +
    "EPSG:2913. geo-import reprojected from the .prj, clipped to the bbox " +
    "and wrote the same geometry convention as everything else.",
  steps: [
    {
      title: "The parcels",
      prose:
        "Every parcel is a (:Parcel) polygon keyed by its taxlot id, with " +
        "loc, geom, bbox and geodesic measures — the convention makes a " +
        "shapefile behave exactly like an Overture import downstream.",
      query: "MATCH (p:Parcel) RETURN count(p) AS parcels",
      view: { center: [-122.6794, 45.5189], zoom: 15.2 },
      show: ["n:Parcel"],
      hide: ["n:Building", "n:Place", "n:Stop"],
    },
    {
      title: "How big is a downtown parcel",
      prose:
        "areaM2 is geodesic and hole-aware, computed at import time in WGS " +
        "84 — no planar projection error from the NAD83 feet the source " +
        "carried.",
      query:
        "MATCH (p:Parcel) RETURN round(min(p.areaM2)) AS smallestM2, " +
        "round(avg(p.areaM2)) AS meanM2, round(max(p.areaM2)) AS largestM2",
      view: { center: [-122.6794, 45.5189], zoom: 15.2 },
      show: ["n:Parcel"],
      hide: ["n:Building", "n:Place", "n:Stop"],
      style: { "n:Parcel": { colorBy: "areaM2" } },
    },
    {
      title: "The largest parcels",
      prose:
        "Big lots are rare downtown; the top of the list is parks, blocks of " +
        "towers and river-adjacent land. Sorted by the stored measure, not by " +
        "parsing geometry.",
      query:
        "MATCH (p:Parcel) " +
        "RETURN p.TLID AS taxlot, round(p.areaM2) AS areaM2 " +
        "ORDER BY areaM2 DESC LIMIT 8",
    },
    {
      title: "Parcels on the map",
      prose:
        "Same polygons, rendered. Everything the map draws flows through the " +
        "convention: geom as WKT, parsed to GeoJSON page-side.",
      query: "MATCH (p:Parcel) RETURN p LIMIT 2000",
      view: { center: [-122.6794, 45.5189], zoom: 14.6 },
      show: ["n:Parcel", "n:Isochrone"],
    },
  ],
};

export default pdxParcelsTour;
