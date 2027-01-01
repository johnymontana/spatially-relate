import { layers, namedFlavor, type Flavor } from "@protomaps/basemaps";
import type { LayerSpecification, StyleSpecification } from "maplibre-gl";

export type MapStyle = "paper" | "night" | "minimal";

const palettes: Record<MapStyle, Partial<Flavor>> = {
  paper: {
    background: "#eef1f7",
    earth: "#f2f3f8",
    buildings: "#dce1ef",
    water: "#9bd7fa",
    park_b: "#aee6d1",
    wood_b: "#b1dbcd",
    scrub_b: "#bdebd8",
    pedestrian: "#e7eadf",
    minor_a: "#ffffff",
    minor_casing: "#dce1ee",
    major_casing_late: "#d2d9e8",
    highway: "#fff5e2",
    highway_casing_late: "#e5d9cb",
    railway: "#b1bacf",
    roads_label_minor: "#69738d",
    roads_label_major: "#4f5976",
    subplace_label: "#707997",
    subplace_label_halo: "#ffffff",
    city_label: "#596584",
    city_label_halo: "#ffffff",
  },
  night: {
    background: "#152138",
    earth: "#1b2541",
    buildings: "#2a365b",
    water: "#0a4364",
    park_b: "#174c4a",
    wood_b: "#16433d",
    scrub_b: "#1e4b44",
    pedestrian: "#263454",
    minor_a: "#384468",
    minor_b: "#404e74",
    major: "#506491",
    highway: "#816a88",
    railway: "#263355",
    roads_label_minor: "#bac6e2",
    roads_label_minor_halo: "#263352",
    roads_label_major: "#d8e2fc",
    roads_label_major_halo: "#293b63",
    subplace_label: "#9eabd6",
    subplace_label_halo: "#1e2945",
    city_label: "#c8d6fa",
    city_label_halo: "#1e2945",
    country_label: "#a3b6da",
  },
  minimal: {
    background: "#f8f9fc",
    earth: "#f8f9fc",
    water: "#e1e7f2",
    park_b: "#e5f2ec",
    wood_b: "#e1f0ed",
    scrub_b: "#e3f3ee",
    minor_a: "#e1e5ee",
    minor_b: "#e1e5ee",
    major: "#d6dcea",
    highway: "#d6dcea",
    railway: "#d0d6e4",
    roads_label_major: "#757f94",
    city_label: "#505d7a",
  },
};

/** Draw the same vector source with progressively less detail at wider scales.
 * Omit POIs, road shields and addresses so they don't compete with graph data. */
export function basemap(style: MapStyle): StyleSpecification {
  const flavor = {
    ...namedFlavor(style === "night" ? "dark" : style === "minimal" ? "white" : "light"),
    ...palettes[style],
    pois: undefined,
  };
  const result: LayerSpecification[] = [];
  for (const layer of layers("world", flavor, { lang: "en" }) as LayerSpecification[]) {
    if (["roads_shields", "roads_oneway", "address_label"].includes(layer.id)) continue;
    if (style === "minimal" && /casing|^buildings$|roads_labels_minor|places_subplace/.test(layer.id))
      continue;
    if (layer.type === "fill" && layer.id === "buildings") {
      // Separate the roof from a shallow offset shadow. Keep the camera north-up
      // and the footprint itself unshifted so overlays line up with the streets.
      result.push({
        ...layer,
        id: "building-shadow",
        paint: {
          "fill-color": style === "night" ? "#0b1327" : "#a6b0ca",
          "fill-translate": [1, 2],
          "fill-opacity": ["interpolate", ["linear"], ["zoom"], 14, 0, 16, 0.55],
        },
      });
      layer.paint = {
        "fill-color": flavor.buildings,
        "fill-opacity": ["interpolate", ["linear"], ["zoom"], 13, 0, 16, 1],
      };
    }
    if (layer.type === "symbol" && layer.layout) {
      if (layer.id === "places_locality") layer.maxzoom = 15;
      if (layer.id === "places_subplace") {
        layer.maxzoom = 17;
        layer.layout["text-size"] = 12;
      }
      if (layer.id.startsWith("roads_labels_")) {
        const major = layer.id === "roads_labels_major";
        layer.layout["symbol-spacing"] = major ? 300 : 380;
        layer.layout["text-padding"] = major ? 8 : 14;
        layer.layout["text-size"] = major ? 12 : ["interpolate", ["linear"], ["zoom"], 15, 10, 18, 12];
        layer.paint = { ...layer.paint, "text-halo-width": 1.4 };
      }
    }
    result.push(layer);
  }
  return {
    version: 8,
    glyphs: "https://cdn.protomaps.com/fonts/pbf/{fontstack}/{range}.pbf",
    sources: {
      world: {
        type: "vector",
        url: "pmtiles://https://data.source.coop/protomaps/openstreetmap/v4.pmtiles",
      },
    },
    layers: result,
  };
}
