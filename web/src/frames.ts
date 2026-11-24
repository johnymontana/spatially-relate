/** Local frames on the map (`docs/conventions.md`, "Local frames").
 *
 * A feature in a local frame is positioned in metres from the frame's own
 * origin, not in longitude and latitude. The map is a globe, so a frame
 * needs a place on it before it can be drawn:
 *
 * - a **georeferenced** frame (`origin` and `bearingDeg` on its
 *   `(:Frame)`) is drawn where it is, turned to its bearing;
 * - a frame with no georeference is drawn as a **plan**: laid flat at a
 *   spot on the equator that means nothing, where the map's projection is
 *   as good as a sheet of paper, with a metre grid instead of a basemap.
 *
 * The conversion happens once, at the store worker's boundary: everything
 * on the main thread (the map, the inspector, the routing tools) sees map
 * coordinates, and a position the user picks is turned back into the
 * frame's metres before it reaches the store. */

/** Where one frame is drawn. */
export interface Placement {
  key: string;
  /** Longitude and latitude of the frame's `(0, 0)` on the map. */
  origin: [number, number];
  /** The direction of the frame's +y axis, degrees clockwise from north. */
  bearingDeg: number;
  /** True when the store says where the frame is; false for a plan. */
  placed: boolean;
  /** `[minX, minY, maxX, maxY]` of its features in metres, when known. */
  extent: [number, number, number, number] | null;
}

/** Metres per degree on the plan sheet, the same along both axes. It is
 * the map's own sphere (MapLibre's and deck.gl's radius), so the scale
 * bar, a circle's radius in metres and a building's height all read true
 * over a plan. */
export const PLAN_METRES_PER_DEGREE = (6371008.8 * Math.PI) / 180;

/** Plans are laid out along the equator this far apart, so two buildings
 * without a georeference do not land on top of each other. */
const PLAN_SPACING_DEG = 0.05;

/** Where the n-th unplaced frame's origin goes on the plan sheet. */
export function planOrigin(index: number): [number, number] {
  return [index * PLAN_SPACING_DEG, 0];
}

/** Metres per degree of longitude and of latitude at a latitude, on the
 * WGS 84 ellipsoid (the usual series; good to a millimetre per kilometre). */
function metresPerDegree(lat: number): [number, number] {
  const phi = (lat * Math.PI) / 180;
  const perLat =
    111132.92 - 559.82 * Math.cos(2 * phi) + 1.175 * Math.cos(4 * phi) - 0.0023 * Math.cos(6 * phi);
  const perLon =
    111412.84 * Math.cos(phi) - 93.5 * Math.cos(3 * phi) + 0.118 * Math.cos(5 * phi);
  return [Math.max(perLon, 1e-6), perLat];
}

function scale(p: Placement): [number, number] {
  return p.placed
    ? metresPerDegree(p.origin[1])
    : [PLAN_METRES_PER_DEGREE, PLAN_METRES_PER_DEGREE];
}

/** A position in the frame's metres as map longitude and latitude. The
 * frame's +y points along its bearing and +x a quarter turn clockwise of
 * it; over a building the tangent plane and the ellipsoid agree to well
 * under a centimetre. */
export function toMap(p: Placement, x: number, y: number): [number, number] {
  const b = (p.bearingDeg * Math.PI) / 180;
  const east = x * Math.cos(b) + y * Math.sin(b);
  const north = -x * Math.sin(b) + y * Math.cos(b);
  const [perLon, perLat] = scale(p);
  return [p.origin[0] + east / perLon, p.origin[1] + north / perLat];
}

/** A map position as the frame's metres: the inverse of [`toMap`]. */
export function fromMap(p: Placement, lon: number, lat: number): [number, number] {
  const [perLon, perLat] = scale(p);
  const east = (lon - p.origin[0]) * perLon;
  const north = (lat - p.origin[1]) * perLat;
  const b = (p.bearingDeg * Math.PI) / 180;
  return [east * Math.cos(b) - north * Math.sin(b), east * Math.sin(b) + north * Math.cos(b)];
}

type Position = number[];

function mapPositions(coords: unknown, f: (c: Position) => Position): unknown {
  if (Array.isArray(coords) && typeof coords[0] === "number") return f(coords as Position);
  if (Array.isArray(coords)) return coords.map((c) => mapPositions(c, f));
  return coords;
}

function mapGeometry(g: GeoJSON.Geometry, f: (c: Position) => Position): GeoJSON.Geometry {
  if (g.type === "GeometryCollection") {
    return { ...g, geometries: g.geometries.map((x) => mapGeometry(x, f)) };
  }
  return { ...g, coordinates: mapPositions(g.coordinates, f) } as GeoJSON.Geometry;
}

/** A geometry in the frame's metres, as map coordinates. */
export function geometryToMap(p: Placement, g: GeoJSON.Geometry): GeoJSON.Geometry {
  return mapGeometry(g, (c) => toMap(p, c[0], c[1]));
}

/** A geometry in map coordinates, as the frame's metres. */
export function geometryFromMap(p: Placement, g: GeoJSON.Geometry): GeoJSON.Geometry {
  return mapGeometry(g, (c) => fromMap(p, c[0], c[1]));
}

/** The frame's extent as a map bounding box `[west, south, east, north]`
 * (the box of its four corners: a turned frame's box is larger than it). */
export function extentOnMap(p: Placement): [number, number, number, number] | null {
  if (!p.extent) return null;
  const [x0, y0, x1, y1] = p.extent;
  const corners = [
    toMap(p, x0, y0),
    toMap(p, x1, y0),
    toMap(p, x1, y1),
    toMap(p, x0, y1),
  ];
  return [
    Math.min(...corners.map((c) => c[0])),
    Math.min(...corners.map((c) => c[1])),
    Math.max(...corners.map((c) => c[0])),
    Math.max(...corners.map((c) => c[1])),
  ];
}

/** The frames a store draws, by key. Frames the store names on features
 * without recording a `(:Frame)` for them are placed as plans as they are
 * met, in the order met. */
export class Frames {
  private byKey = new Map<string, Placement>();
  private plans = 0;

  constructor(known: Placement[] = []) {
    for (const p of known) {
      this.byKey.set(p.key, p);
      if (!p.placed) this.plans += 1;
    }
  }

  /** A frame recorded by the store: georeferenced when it has both an
   * origin and a bearing, a plan otherwise. */
  static placement(
    key: string,
    origin: [number, number] | null,
    bearingDeg: number | null,
    planIndex: number,
    extent: Placement["extent"] = null,
  ): Placement {
    const placed = origin !== null && bearingDeg !== null;
    return {
      key,
      origin: placed ? origin : planOrigin(planIndex),
      bearingDeg: placed ? bearingDeg : 0,
      placed,
      extent,
    };
  }

  get(key: string): Placement {
    let p = this.byKey.get(key);
    if (!p) {
      p = Frames.placement(key, null, null, this.plans);
      this.plans += 1;
      this.byKey.set(key, p);
    }
    return p;
  }

  has(key: string): boolean {
    return this.byKey.has(key);
  }

  list(): Placement[] {
    return [...this.byKey.values()];
  }

  /** The one frame of a store that has exactly one: what a bare
   * Cartesian point in a query result is read in. */
  only(): Placement | null {
    return this.byKey.size === 1 ? this.list()[0] : null;
  }

  /** The frame whose extent holds a map position, nearest first; the
   * plan a pointer is over. */
  at(lon: number, lat: number, marginM = 25): Placement | null {
    let best: Placement | null = null;
    let bestArea = Infinity;
    for (const p of this.byKey.values()) {
      if (!p.extent) continue;
      const [x, y] = fromMap(p, lon, lat);
      const [x0, y0, x1, y1] = p.extent;
      if (x < x0 - marginM || x > x1 + marginM || y < y0 - marginM || y > y1 + marginM) continue;
      const area = (x1 - x0) * (y1 - y0);
      if (area < bestArea) {
        best = p;
        bestArea = area;
      }
    }
    return best;
  }
}

/** A stored point as the engine returns it: geographic or Cartesian. */
export interface StoredPoint {
  longitude?: number;
  latitude?: number;
  x?: number;
  y?: number;
}

export function isGeographic(v: unknown): v is { longitude: number; latitude: number } {
  const p = v as StoredPoint | null;
  return (
    typeof p === "object" &&
    p !== null &&
    typeof p.longitude === "number" &&
    typeof p.latitude === "number"
  );
}

export function isCartesian(v: unknown): v is { x: number; y: number } {
  const p = v as StoredPoint | null;
  return (
    typeof p === "object" &&
    p !== null &&
    typeof p.x === "number" &&
    typeof p.y === "number" &&
    typeof p.longitude !== "number"
  );
}

/** A stored point as a map position: a geographic one as it is, a
 * Cartesian one through its frame (`frame`: the key the point's feature
 * names, or the store's only frame when the point came bare). Null when
 * there is nothing to place it by. */
export function pointOnMap(
  frames: Frames,
  loc: unknown,
  frame?: unknown,
): [number, number] | null {
  if (isGeographic(loc)) return [loc.longitude, loc.latitude];
  if (!isCartesian(loc)) return null;
  const p = typeof frame === "string" && frame ? frames.get(frame) : frames.only();
  return p ? toMap(p, loc.x, loc.y) : null;
}
