/** Wire-envelope rows → GeoJSON: a query result renders on the map when it
 * carries the convention's geometry properties (`docs/conventions.md`):
 * `geom` (WKT), or a `loc` point. Node values arrive as
 * `{id, kind: "node", labels, properties}`; points as
 * `{crs, srid, latitude, longitude}`. */

import type { Envelope } from "./store/client";

interface RelPoint {
  latitude: number;
  longitude: number;
}

export function isPoint(value: unknown): value is RelPoint {
  return (
    typeof value === "object" &&
    value !== null &&
    typeof (value as RelPoint).longitude === "number" &&
    typeof (value as RelPoint).latitude === "number"
  );
}

/** Split a WKT coordinate list ("x y, x y, …") into positions. */
function parseCoordList(text: string): [number, number][] {
  const out: [number, number][] = [];
  for (const pair of text.split(",")) {
    const parts = pair.trim().split(/\s+/).map(Number);
    if (parts.length >= 2 && Number.isFinite(parts[0]) && Number.isFinite(parts[1])) {
      out.push([parts[0], parts[1]]);
    }
  }
  return out;
}

/** The parenthesised groups at the top level of a WKT body:
 * "(a), (b)" gives ["a", "b"], with nested parentheses kept inside. */
function groups(body: string): string[] {
  const out: string[] = [];
  let depth = 0;
  let start = -1;
  for (let i = 0; i < body.length; i++) {
    const c = body[i];
    if (c === "(") {
      if (depth === 0) start = i + 1;
      depth += 1;
    } else if (c === ")") {
      depth -= 1;
      if (depth === 0 && start >= 0) {
        out.push(body.slice(start, i));
        start = -1;
      }
    }
  }
  return out;
}

function rings(body: string): [number, number][][] {
  return groups(body)
    .map(parseCoordList)
    .filter((ring) => ring.length >= 4);
}

/** Parse the convention's WKT (lon/lat order, WGS 84): the six simple
 * and multi geometry kinds. Null on anything else, or on an empty one. */
export function parseWkt(wkt: string): GeoJSON.Geometry | null {
  const m =
    /^\s*(MULTIPOINT|MULTILINESTRING|MULTIPOLYGON|POINT|LINESTRING|POLYGON)\s*(?:Z\s*)?\((.*)\)\s*$/is.exec(
      wkt,
    );
  if (!m) return null;
  const kind = m[1].toUpperCase();
  const body = m[2].trim();
  switch (kind) {
    case "POINT": {
      const coords = parseCoordList(body);
      return coords.length === 1 ? { type: "Point", coordinates: coords[0] } : null;
    }
    case "LINESTRING": {
      const coords = parseCoordList(body);
      return coords.length >= 2 ? { type: "LineString", coordinates: coords } : null;
    }
    case "POLYGON": {
      const r = rings(body);
      return r.length > 0 ? { type: "Polygon", coordinates: r } : null;
    }
    case "MULTIPOINT": {
      // Both "(1 2), (3 4)" and the bare "1 2, 3 4" are in use.
      const coords = body.includes("(")
        ? groups(body).flatMap(parseCoordList)
        : parseCoordList(body);
      return coords.length > 0 ? { type: "MultiPoint", coordinates: coords } : null;
    }
    case "MULTILINESTRING": {
      const lines = groups(body)
        .map(parseCoordList)
        .filter((l) => l.length >= 2);
      return lines.length > 0 ? { type: "MultiLineString", coordinates: lines } : null;
    }
    default: {
      const polygons = groups(body)
        .map(rings)
        .filter((p) => p.length > 0);
      return polygons.length > 0 ? { type: "MultiPolygon", coordinates: polygons } : null;
    }
  }
}

/** The geometry of a convention node's properties: `geom` WKT first, the
 * `loc` representative point as fallback. */
export function geometryFromProps(
  props: Record<string, unknown>,
): GeoJSON.Geometry | null {
  if (typeof props.geom === "string") {
    const geometry = parseWkt(props.geom);
    if (geometry) return geometry;
  }
  if (isPoint(props.loc)) {
    return { type: "Point", coordinates: [props.loc.longitude, props.loc.latitude] };
  }
  return null;
}

/** Turn one envelope value into features when it carries geometry. */
function collect(value: unknown, features: GeoJSON.Feature[]): void {
  if (isPoint(value)) {
    features.push({
      type: "Feature",
      geometry: {
        type: "Point",
        coordinates: [value.longitude, value.latitude],
      },
      properties: {},
    });
    return;
  }
  if (typeof value !== "object" || value === null) return;
  const node = value as {
    labels?: unknown;
    properties?: unknown;
  };
  if (
    typeof node.properties === "object" &&
    node.properties !== null &&
    !Array.isArray(node.properties)
  ) {
    const props = node.properties as Record<string, unknown>;
    const geometry = geometryFromProps(props);
    if (geometry) {
      features.push({
        type: "Feature",
        geometry,
        properties: {
          key: props.key ?? null,
          name: props.name ?? null,
          label: Array.isArray(node.labels) ? String(node.labels[0] ?? "") : null,
        },
      });
    }
  }
}

/** Every geometry-bearing value in a query result, as one FeatureCollection
 * for the map's GeoJSON layer. */
export function envelopeToFeatures(env: Envelope): GeoJSON.FeatureCollection {
  const features: GeoJSON.Feature[] = [];
  for (const row of env.rows) {
    for (const value of Object.values(row)) collect(value, features);
  }
  return { type: "FeatureCollection", features };
}
