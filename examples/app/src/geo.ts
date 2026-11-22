/** Wire-envelope rows → GeoJSON: a query result renders on the map when it
 * carries the convention's geometry properties (`docs/conventions.md`):
 * `geom` (WKT), or a `loc` point. Node values arrive as
 * `{id, kind: "node", labels, properties}`; points as
 * `{crs, srid, latitude, longitude}`. */

import type { Envelope } from "./client";

interface RelPoint {
  latitude: number;
  longitude: number;
}

function isPoint(value: unknown): value is RelPoint {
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

/** Parse the convention's WKT (lon/lat order, WGS 84): Point, LineString
 * and Polygon (the shapes the showcase stores carry). Null on anything else. */
export function parseWkt(wkt: string): GeoJSON.Geometry | null {
  const m = /^\s*(POINT|LINESTRING|POLYGON)\s*\((.*)\)\s*$/is.exec(wkt);
  if (!m) return null;
  const kind = m[1].toUpperCase();
  const body = m[2].trim();
  if (kind === "POINT") {
    const coords = parseCoordList(body);
    return coords.length === 1
      ? { type: "Point", coordinates: coords[0] }
      : null;
  }
  if (kind === "LINESTRING") {
    const coords = parseCoordList(body);
    return coords.length >= 2
      ? { type: "LineString", coordinates: coords }
      : null;
  }
  // POLYGON: the body is one or more parenthesised rings.
  const rings: [number, number][][] = [];
  const ringRe = /\(([^()]*)\)/g;
  let r: RegExpExecArray | null;
  while ((r = ringRe.exec(body)) !== null) {
    const ring = parseCoordList(r[1]);
    if (ring.length >= 4) rings.push(ring);
  }
  return rings.length > 0 ? { type: "Polygon", coordinates: rings } : null;
}

/** The geometry of a convention node's properties: `geom` WKT first, the
 * `loc` representative point as fallback. */
function geometryFromProps(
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
          labels: Array.isArray(node.labels) ? node.labels.join(":") : null,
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
