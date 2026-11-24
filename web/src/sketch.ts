/** The import area: drawn on the map (Sketch) or set from a place search,
 * painted by showArea. The remote imports (Overture, URLs) need one. */

import * as maplibregl from "maplibre-gl";
import { setCursor } from "./cursor";

/** The import area, exactly as `importOverture`/`importUrl` take it. */
export interface Area {
  /** "minLon,minLat,maxLon,maxLat" */
  bbox?: string;
  /** A GeoJSON Polygon geometry (WGS 84, RFC 7946 ring orientation). */
  polygon?: string;
  /** One-line human description for the panel. */
  label: string;
}

const SKETCH_SOURCE = "sketch-area";
const EMPTY_SKETCH: GeoJSON.FeatureCollection = {
  type: "FeatureCollection",
  features: [],
};

/** A click within this many pixels of the first vertex closes a polygon. */
const CLOSE_RADIUS_PX = 20;

function ringOrientation(ring: [number, number][]): number {
  let sum = 0;
  for (let i = 0; i < ring.length - 1; i++) {
    sum += ring[i][0] * ring[i + 1][1] - ring[i + 1][0] * ring[i][1];
  }
  return sum; // > 0: counter-clockwise, the RFC 7946 exterior ring
}

/** Paint `area` on the sketch layer (null clears it). */
export function showArea(map: maplibregl.Map, area: Area | null): void {
  const source = map.getSource(SKETCH_SOURCE) as maplibregl.GeoJSONSource;
  if (!source) return;
  let geometry: GeoJSON.Geometry | null = null;
  if (area?.bbox) {
    const [w, s, e, n] = area.bbox.split(",").map(Number);
    if ([w, s, e, n].every((v) => Number.isFinite(v))) {
      geometry = {
        type: "Polygon",
        coordinates: [
          [
            [w, s],
            [e, s],
            [e, n],
            [w, n],
            [w, s],
          ],
        ],
      };
    }
  } else if (area?.polygon) {
    geometry = JSON.parse(area.polygon) as GeoJSON.Polygon;
  }
  source.setData(
    geometry
      ? {
          type: "FeatureCollection",
          features: [{ type: "Feature", properties: {}, geometry }],
        }
      : EMPTY_SKETCH,
  );
}

/** Draws the import area on the map: drag for a bbox, click for polygon
 * vertices (a click near the first vertex, or enough of them, closes it),
 * Esc or a new start cancels. The finished area lands in the callback. */
export class Sketch {
  private map: maplibregl.Map;
  private mode: "bbox" | "polygon" | null = null;
  private done: ((area: Area | null) => void) | null = null;
  private origin: maplibregl.LngLat | null = null;
  private vertices: [number, number][] = [];

  constructor(map: maplibregl.Map) {
    this.map = map;
    map.on("load", () => {
      map.addSource(SKETCH_SOURCE, { type: "geojson", data: EMPTY_SKETCH });
      map.addLayer({
        id: "sketch-fill",
        type: "fill",
        source: SKETCH_SOURCE,
        filter: ["==", ["geometry-type"], "Polygon"],
        paint: { "fill-color": "#ffd43b", "fill-opacity": 0.15 },
      });
      map.addLayer({
        id: "sketch-line",
        type: "line",
        source: SKETCH_SOURCE,
        filter: ["!=", ["geometry-type"], "Point"],
        paint: { "line-color": "#ffd43b", "line-width": 2 },
      });
    });
    map.on("mousedown", (e) => this.down(e));
    map.on("mousemove", (e) => this.move(e));
    map.on("mouseup", (e) => this.up(e));
    map.on("click", (e) => this.click(e));
  }

  active(): boolean {
    return this.mode !== null;
  }

  start(mode: "bbox" | "polygon", done: (area: Area | null) => void): void {
    this.cancel();
    this.mode = mode;
    this.done = done;
    this.origin = null;
    this.vertices = [];
    setCursor(this.map, "crosshair");
    if (mode === "bbox") this.map.dragPan.disable();
  }

  /** Abandon the current sketch: no result, sketch layer cleared. */
  cancel(): void {
    const done = this.mode !== null ? this.done : null;
    this.reset();
    done?.(null);
  }

  /** Clear the sketch state (and layer) without reporting anything. */
  private reset(): void {
    this.mode = null;
    this.done = null;
    this.origin = null;
    this.vertices = [];
    setCursor(this.map, "");
    this.map.dragPan.enable();
    showArea(this.map, null);
  }

  private down(e: maplibregl.MapMouseEvent): void {
    if (this.mode === "bbox") this.origin = e.lngLat;
  }

  private move(e: maplibregl.MapMouseEvent): void {
    if (this.mode !== "bbox" || !this.origin) return;
    showArea(this.map, rectArea(this.origin, e.lngLat));
  }

  private up(e: maplibregl.MapMouseEvent): void {
    if (this.mode !== "bbox" || !this.origin) return;
    const origin = this.origin;
    const done = this.done;
    this.reset();
    const area = rectArea(origin, e.lngLat);
    if (!area) return; // a click, not a drag: nothing drawn
    done?.(area);
  }

  private click(e: maplibregl.MapMouseEvent): void {
    if (this.mode !== "polygon") return;
    const [lng, lat] = [e.lngLat.lng, e.lngLat.lat];
    const first = this.vertices[0];
    if (first && this.vertices.length >= 3) {
      const px = this.map.project([first[0], first[1]]);
      if (Math.hypot(px.x - e.point.x, px.y - e.point.y) < CLOSE_RADIUS_PX) {
        this.close();
        return;
      }
    }
    this.vertices.push([lng, lat]);
    this.renderOpen();
  }

  /** Finish the polygon from the vertices so far. */
  private close(): void {
    const done = this.done;
    const drawn = this.vertices;
    this.reset();
    // Drop consecutive duplicate vertices, close the ring.
    const ring: [number, number][] = [];
    for (const v of drawn) {
      const prev = ring[ring.length - 1];
      if (!prev || Math.abs(prev[0] - v[0]) > 1e-9 || Math.abs(prev[1] - v[1]) > 1e-9) {
        ring.push(v);
      }
    }
    if (ring.length < 3) return;
    const closed: [number, number][] = [...ring, ring[0]];
    if (ringOrientation(closed) < 0) closed.reverse();
    const polygon: GeoJSON.Polygon = { type: "Polygon", coordinates: [closed] };
    done?.({
      polygon: JSON.stringify(polygon),
      label: `polygon (${ring.length} vertices)`,
    });
  }

  private renderOpen(): void {
    const source = this.map.getSource(SKETCH_SOURCE) as maplibregl.GeoJSONSource;
    if (!source) return;
    const geometry: GeoJSON.Geometry =
      this.vertices.length === 1
        ? { type: "Point", coordinates: this.vertices[0] }
        : { type: "LineString", coordinates: this.vertices };
    source.setData({
      type: "FeatureCollection",
      features: [{ type: "Feature", properties: {}, geometry }],
    });
  }
}

/** The bbox from two corners, or null when they are (almost) the same. */
function rectArea(
  a: maplibregl.LngLat,
  b: maplibregl.LngLat,
): Area | null {
  const w = Math.min(a.lng, b.lng);
  const e = Math.max(a.lng, b.lng);
  const s = Math.min(a.lat, b.lat);
  const n = Math.max(a.lat, b.lat);
  if (e - w < 1e-4 || n - s < 1e-4) return null;
  return { bbox: `${w},${s},${e},${n}`, label: `bbox ${w},${s},${e},${n}` };
}
