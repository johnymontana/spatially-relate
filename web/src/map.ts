/** The MapLibre map: a self-contained blank base style (no external
 * tiles, so the app works offline) and one GeoJSON source with a layer
 * per geometry kind for the imported features. */

import maplibregl from "maplibre-gl";
import "maplibre-gl/dist/maplibre-gl.css";

export const SOURCE_ID = "imported-features";

const EMPTY: GeoJSON.FeatureCollection = {
  type: "FeatureCollection",
  features: [],
};

export function createMap(container: HTMLElement): maplibregl.Map {
  const map = new maplibregl.Map({
    container,
    style: {
      version: 8,
      sources: {},
      layers: [
        {
          id: "background",
          type: "background",
          paint: { "background-color": "#0d1117" },
        },
      ],
    },
    center: [-122.677, 45.518],
    zoom: 13,
    attributionControl: false,
  });
  map.addControl(new maplibregl.NavigationControl(), "top-left");
  map.on("load", () => {
    map.addSource(SOURCE_ID, { type: "geojson", data: EMPTY });
    map.addLayer({
      id: "features-fill",
      type: "fill",
      source: SOURCE_ID,
      filter: ["==", ["geometry-type"], "Polygon"],
      paint: { "fill-color": "#4dabf7", "fill-opacity": 0.3 },
    });
    map.addLayer({
      id: "features-line",
      type: "line",
      source: SOURCE_ID,
      filter: ["!=", ["geometry-type"], "Point"],
      paint: { "line-color": "#4dabf7", "line-width": 2 },
    });
    map.addLayer({
      id: "features-circle",
      type: "circle",
      source: SOURCE_ID,
      filter: ["==", ["geometry-type"], "Point"],
      paint: { "circle-radius": 5, "circle-color": "#ffd43b" },
    });
  });
  return map;
}

export function setFeatures(
  map: maplibregl.Map,
  fc: GeoJSON.FeatureCollection,
): void {
  const source = map.getSource(SOURCE_ID) as maplibregl.GeoJSONSource;
  source?.setData(fc);
}

/** Fit the map to the features' bounding box (once, after first data). */
export function fitToFeatures(
  map: maplibregl.Map,
  fc: GeoJSON.FeatureCollection,
): void {
  const bounds = new maplibregl.LngLatBounds();
  const visit = (coords: unknown): void => {
    if (
      Array.isArray(coords) &&
      coords.length >= 2 &&
      typeof coords[0] === "number"
    ) {
      bounds.extend(coords as [number, number]);
    } else if (Array.isArray(coords)) {
      coords.forEach(visit);
    }
  };
  for (const f of fc.features) {
    if (f.geometry && "coordinates" in f.geometry) visit(f.geometry.coordinates);
  }
  if (!bounds.isEmpty()) {
    map.fitBounds(bounds, { padding: 60, maxZoom: 16, duration: 0 });
  }
}
