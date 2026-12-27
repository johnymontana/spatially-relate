// No graph engine, URL reader or format detection. Only the geometry kernel.
import init, { localQuery } from "./generated/relate_geo_local.js";
let ready;
const depth = { Point: 0, LineString: 1, MultiLineString: 2, Polygon: 2, MultiPolygon: 3 };
function checkLine(type, line) {
  if (line.length < 2) throw TypeError("Invalid line");
  if (type.endsWith("Polygon") && (line.length < 4 || line[0].some((v, i) => line.at(-1)[i] !== v)))
    throw TypeError("Open ring");
}
export function toWkt({ type, coordinates }) {
  if (typeof type !== "string" || !Object.hasOwn(depth, type)) throw TypeError("Unsupported geometry");
  function encode(part, n) {
    if (!Array.isArray(part) || part.length < 1) throw TypeError("Empty geometry");
    if (n === 0) {
      if (part.length < 2) throw TypeError("Invalid XY");
      for (const v of part) if (!Number.isFinite(v)) throw TypeError("Invalid XY");
      return part[0] + " " + part[1];
    }
    if (n === 1) checkLine(type, part);
    return "(" + Array.from(part, (item) => encode(item, n - 1)).join(",") + ")";
  }
  const body = encode(coordinates, depth[type]);
  return type.toUpperCase() + (type === "Point" ? "(" + body + ")" : body);
}

// Read only non-empty XY shapes. The type fixes the nesting depth, including
// the distinction between a polygon's rings and a multipolygon's components.
export function fromWkt(wkt) {
  const head = typeof wkt === "string" && /^\s*([a-z]+)\s*/i.exec(wkt);
  const type = head && Object.keys(depth).find((name) => name.toUpperCase() === head[1].toUpperCase());
  if (!type) throw TypeError("Unsupported WKT geometry");
  const number = /[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?/.source;
  const token = new RegExp(`(?:([(),])|(${number})\\s+(${number}))\\s*`, "iy");
  token.lastIndex = head[0].length;
  function read() {
    const match = token.exec(wkt);
    if (!match) throw TypeError("Invalid XY WKT");
    if (match[1]) return match[1];
    const point = [Number(match[2]), Number(match[3])];
    if (!point.every(Number.isFinite)) throw TypeError("Invalid XY");
    return point;
  }
  function decode(n) {
    if (!n) {
      const point = read();
      if (!Array.isArray(point)) throw TypeError("Expected XY");
      return point;
    }
    if (read() !== "(") throw TypeError("Expected (");
    const items = [];
    let separator;
    do {
      items.push(decode(n - 1));
      separator = read();
    } while (separator === ",");
    if (separator !== ")") throw TypeError("Expected )");
    if (n === 1 && type !== "Point") checkLine(type, items);
    return items;
  }
  const body = decode(depth[type] || 1);
  if (token.lastIndex !== wkt.length || (type === "Point" && body.length !== 1)) throw TypeError("Invalid WKT");
  return { type, coordinates: type === "Point" ? body[0] : body };
}

function checkFrame(input, frame) {
  if (input.crs != null || (input.frame !== undefined && input.frame !== frame))
    throw TypeError("Unexpected CRS or frame mismatch");
}
function feature(input, frame) {
  checkFrame(input, frame);
  if (!("geometry" in input)) return input;
  if ("geom" in input) throw TypeError("Expected either geom or geometry");
  const { geometry, ...row } = input;
  checkFrame(geometry, frame);
  return { ...row, frame, geom: toWkt(geometry) };
}
function rows(input, frame) {
  checkFrame(input, frame);
  if (input.type !== "FeatureCollection" || !Array.isArray(input.features))
    throw TypeError("Expected GeoJSON feature collection");
  return input.features.map((f) => {
    checkFrame(f, frame);
    checkFrame(f.geometry, frame);
    if (f.type !== "Feature" || typeof f.id !== "string" || !f.id.trim())
      throw TypeError("Expected string feature id in the declared frame");
    return { id: f.id, frame, geom: toWkt(f.geometry) };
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
  function metric(operation, first, rest, { frame = first.frame, ...options }) {
    options.signal?.throwIfAborted();
    if (typeof frame !== "string" || !frame.trim() || frame === "WGS84")
      throw TypeError("Expected a named local metric frame");
    return run(operation, { frame, ...options }, [feature(first, frame)], rest.map((f) => feature(f, frame)));
  }
  return {
    join({ left, right, frame = "WGS84", ...options }) {
      options.signal?.throwIfAborted();
      return run("join", { frame, ...options }, rows(left, frame), rows(right, frame));
    },
    proximity({ route, targets, ...options }) {
      return metric("proximity", route, targets, options);
    },
    partition({ parent, parts, includeGeometry = false, ...options }) {
      if (typeof includeGeometry !== "boolean") throw TypeError("Expected boolean includeGeometry");
      const result = metric("partition", parent, parts, options);
      if (includeGeometry) {
        for (const face of result.faces) face.geometry = fromWkt(face.geom);
        // The kernel has charged the WKT result. Also bound the expanded JSON.
        if (new TextEncoder().encode(JSON.stringify(result)).length > (options.maxBytes ?? 8 * 1024 * 1024))
          throw RangeError("result byte limit");
      }
      return result;
    },
  };
}
export { exclusionIndex } from "./exclusions.js";
