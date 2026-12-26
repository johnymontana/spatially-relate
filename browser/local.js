// No graph engine, URL reader or format detection. Only the geometry kernel.
import init, { localQuery } from "./generated/relate_geo_local.js";
let ready;
const depth = { Point: 0, LineString: 1, MultiLineString: 2, Polygon: 2, MultiPolygon: 3 };
function geometry({ type, coordinates }) {
  if (!Object.hasOwn(depth, type)) throw TypeError("Unsupported GeoJSON geometry");
  const polygon = type.endsWith("Polygon");
  function encode(part, n) {
    if (!Array.isArray(part) || part.length < 1) throw TypeError("Empty geometry");
    if (n === 0) {
      if (part.length < 2 || !part.every(Number.isFinite)) throw TypeError("Invalid XY");
      return part[0] + " " + part[1];
    }
    if (n === 1 && polygon && (part.length < 4 || part[0].some((v, i) => part.at(-1)[i] !== v)))
      throw Error("Open ring");
    return "(" + part.map((item) => encode(item, n - 1)).join(",") + ")";
  }
  const body = encode(coordinates, depth[type]);
  return type.toUpperCase() + (type === "Point" ? "(" + body + ")" : body);
}
function rows(input, frame) {
  if (input.type !== "FeatureCollection" || !Array.isArray(input.features) || input.crs != null)
    throw TypeError("Expected GeoJSON feature collection");
  return input.features.map((f) => {
    if (
      f.type !== "Feature" ||
      typeof f.id !== "string" ||
      !f.id.trim() ||
      (f.frame != null && f.frame !== frame)
    )
      throw TypeError("Expected string feature id in the declared frame");
    return { id: f.id, frame, geom: geometry(f.geometry) };
  });
}
export async function openLocal({ localWasm } = {}) {
  ready ??= init({ module_or_path: localWasm }).catch((e) => {
    ready = undefined;
    throw e;
  });
  await ready;
  function run(operation, { signal, ...options }, left, right) {
    signal?.throwIfAborted();
    const json = JSON.stringify({ ...options, left, right }, (_, v) => {
      if (typeof v === "number" && !Number.isFinite(v)) throw RangeError("Invalid numeric input");
      return v;
    });
    return JSON.parse(localQuery(operation, json));
  }
  return {
    join({ left, right, frame = "WGS84", ...options }) {
      options.signal?.throwIfAborted();
      return run("join", { frame, ...options }, rows(left, frame), rows(right, frame));
    },
    proximity({ route, targets, ...options }) {
      return run("proximity", { frame: route.frame, ...options }, [route], targets);
    },
    partition({ parent, parts, ...options }) {
      return run("partition", { frame: parent.frame, ...options }, [parent], parts);
    },
  };
}
export { exclusionIndex } from "./exclusions.js";
