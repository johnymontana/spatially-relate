/** The deck.gl overlay: the layers MapLibre has no mark for — arcs for
 * relationships between two located nodes, and later trips, hexagons and
 * the graph itself. It is interleaved with the map (one WebGL context,
 * one camera, the globe included), so a deck layer sits in the style's
 * layer order like any other: `beforeId` names the style layer it goes
 * under. */

import { MapLibreOverlay } from "@deck.gl/maplibre";
import { ArcLayer, ScatterplotLayer } from "@deck.gl/layers";
import type { Layer, PickingInfo } from "@deck.gl/core";
import type * as maplibregl from "maplibre-gl";
import { currentCursor } from "./cursor";

export type RGB = [number, number, number];

/** "#rrggbb" as deck.gl's colour triple. */
export function rgb(hex: string): RGB {
  const n = Number.parseInt(hex.replace("#", ""), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

export class DeckLayers {
  private overlay: MapLibreOverlay;
  private layers = new Map<string, Layer>();

  /** Call once the map's style has loaded. */
  constructor(map: maplibregl.Map) {
    this.overlay = new MapLibreOverlay({
      interleaved: true,
      layers: [],
      // The canvas is the map's: its cursor stays the app's to choose.
      getCursor: () => currentCursor(),
    });
    map.addControl(this.overlay);
  }

  /** Add or replace the layer with this id; null removes it. */
  set(id: string, layer: Layer | null): void {
    if (layer) this.layers.set(id, layer);
    else this.layers.delete(id);
    this.overlay.setProps({ layers: [...this.layers.values()] });
  }

  /** Remove every layer whose id starts with `prefix`. */
  clear(prefix: string): void {
    for (const id of [...this.layers.keys()]) {
      if (id.startsWith(prefix)) this.layers.delete(id);
    }
    this.overlay.setProps({ layers: [...this.layers.values()] });
  }

  /** The top pickable deck object under a pixel point, or null. */
  pick(x: number, y: number): PickingInfo | null {
    if (this.layers.size === 0) return null;
    return this.overlay.pickObject({ x, y, radius: 4 });
  }
}

/** One relationship type as arcs between its endpoints: faint at the
 * start node and full at the end node, so direction reads without an
 * arrowhead. The arcs lean over (`getTilt`) so they curve in a top-down
 * view too, not only at a pitch. `paint` colours and weights each arc
 * (a layer styled by a property); without it they share `color`. */
export function arcLayer(
  id: string,
  features: GeoJSON.Feature[],
  color: string,
  visible: boolean,
  beforeId: string,
  opacity = 1,
  paint?: { color: (f: GeoJSON.Feature) => string; width: (f: GeoJSON.Feature) => number; key: string },
): Layer {
  const one = rgb(color);
  const of = (f: GeoJSON.Feature): RGB => (paint ? rgb(paint.color(f)) : one);
  return new ArcLayer<GeoJSON.Feature>({
    id,
    data: features,
    visible,
    opacity,
    pickable: true,
    autoHighlight: true,
    highlightColor: [255, 255, 255, 220],
    getSourcePosition: (f) => (f.geometry as GeoJSON.LineString).coordinates[0] as [number, number],
    getTargetPosition: (f) => (f.geometry as GeoJSON.LineString).coordinates[1] as [number, number],
    getSourceColor: (f) => [...of(f), 70] as [number, number, number, number],
    getTargetColor: (f) => [...of(f), 230] as [number, number, number, number],
    getWidth: (f) => (paint ? paint.width(f) : 1.5),
    widthMinPixels: 1,
    getHeight: 0.35,
    getTilt: 70,
    updateTriggers: {
      getSourceColor: [color, paint?.key],
      getTargetColor: [color, paint?.key],
      getWidth: paint?.key,
    },
    // Interleaved: where the layer sits in the map style's order.
    // @ts-expect-error `beforeId` is read by the MapLibre overlay, not typed on the layer.
    beforeId,
  });
}

/** One neighbour of an inspected node, for the expansion layers. */
export interface Spoke {
  from: [number, number];
  to: [number, number];
  color: RGB;
  /** True when the relationship points away from the inspected node. */
  out: boolean;
  label: string;
  key: string;
}

/** An inspected node's relationships, fanned out on the map: an arc to
 * each located neighbour (bright at whichever end the relationship
 * points to) and a dot on the neighbour. Above everything else. */
export function expansionLayers(spokes: Spoke[]): Layer[] {
  return [
    new ArcLayer<Spoke>({
      id: "expand:arcs",
      data: spokes,
      getSourcePosition: (s) => (s.out ? s.from : s.to),
      getTargetPosition: (s) => (s.out ? s.to : s.from),
      getSourceColor: (s) => [...s.color, 90] as [number, number, number, number],
      getTargetColor: (s) => [...s.color, 255] as [number, number, number, number],
      getWidth: 2,
      widthMinPixels: 1.5,
      getHeight: 0.4,
      getTilt: 70,
    }),
    new ScatterplotLayer<Spoke>({
      id: "expand:nodes",
      data: spokes,
      pickable: true,
      getPosition: (s) => s.to,
      getFillColor: (s) => s.color,
      getLineColor: [255, 255, 255],
      stroked: true,
      lineWidthMinPixels: 1.5,
      radiusUnits: "pixels",
      getRadius: 5,
    }),
  ];
}
