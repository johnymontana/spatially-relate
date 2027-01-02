// SPDX-License-Identifier: Apache-2.0
// Full support of a disc swept along a local straight segment. The ring is
// only a drawing aid. Predicates use analytic distances to the uncut source.
const EPS = 1e-6; // m, boundary classification only
const LIMIT = 100000;
const name = (v) => typeof v === "string" && v.trim().length > 0;
const good = (p) =>
  Array.isArray(p) && p.length === 2 && p.every((v) => Number.isFinite(v) && Math.abs(v) <= 1e9);
const same = (a, b) => a[0] === b[0] && a[1] === b[1];
const side = (a, b, p) => (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
const opposite = (a, b) => (a > 0 && b < 0) || (a < 0 && b > 0);
function crosses(a, b, p, q) {
  return opposite(side(a, b, p), side(a, b, q)) && opposite(side(p, q, a), side(p, q, b));
}
function squared(p, a, b) {
  const u = b[0] - a[0],
    v = b[1] - a[1],
    length = u * u + v * v;
  const dx = p[0] - a[0],
    dy = p[1] - a[1];
  const t = length ? Math.max(0, Math.min(1, (u * dx + v * dy) / length)) : 0;
  return (dx - t * u) ** 2 + (dy - t * v) ** 2;
}
function on(a, b, p) {
  return side(a, b, p) === 0 && (p[0] - a[0]) * (p[0] - b[0]) <= 0 && (p[1] - a[1]) * (p[1] - b[1]) <= 0;
}
function contains(ring, p) {
  let inside = false;
  for (let i = 1; i < ring.length; i++) {
    const a = ring[i - 1],
      b = ring[i];
    if (on(a, b, p)) return 0;
    if (a[1] > p[1] !== b[1] > p[1] && p[0] < a[0] + ((b[0] - a[0]) * (p[1] - a[1])) / (b[1] - a[1]))
      inside = !inside;
  }
  return inside ? 1 : -1;
}
function interior(poly, p) {
  return contains(poly[0], p) > 0 && poly.every((r, i) => !i || contains(r, p) < 0);
}
function coordinateList(list, closed) {
  if (!Array.isArray(list) || list.length < (closed ? 4 : 2) || !list.every(good)) return false;
  if (closed && !same(list[0], list.at(-1))) return false;
  for (let i = 1; i < list.length; i++) if (same(list[i - 1], list[i])) return false;
  return true;
}
// Validate simple rings without squaring the size of long survey records.
// Distinct rings may meet at isolated vertices, but never cross or share arcs.
function valid(polys) {
  const edges = [];
  for (const poly of polys) {
    if (!Array.isArray(poly) || !poly.length) return false;
    for (const [h, r] of poly.entries()) {
      if (!coordinateList(r, true)) return false;
      if (h && contains(poly[0], r[0]) < 0) return false;
      for (let j = 1; j < h; j++)
        if (contains(poly[j], r[0]) > 0 || contains(r, poly[j][0]) > 0) return false;
      let area = 0;
      for (let i = 1; i < r.length; i++) {
        const p = r[i - 1],
          q = r[i],
          z = r[i + 1] ?? r[1];
        area += side(r[0], p, q);
        if (on(p, q, z) || on(q, z, p)) return false;
        edges.push({
          r,
          i,
          p,
          q,
          x: Math.min(p[0], q[0]),
          max: Math.max(p[0], q[0]),
          y: Math.min(p[1], q[1]),
          top: Math.max(p[1], q[1]),
        });
      }
      if (!area) return false;
    }
  }
  edges.sort((a, b) => a.x - b.x);
  let tests = 0;
  for (let i = 0; i < edges.length; i++) {
    const a = edges[i];
    for (let j = i + 1; j < edges.length && edges[j].x <= a.max; j++) {
      if (++tests > 2e7) return false;
      const b = edges[j];
      if (a.top < b.y || b.top < a.y) continue;
      if (a.r === b.r && [1, a.r.length - 2].includes(Math.abs(a.i - b.i))) continue;
      if (crosses(a.p, a.q, b.p, b.q)) return false;
      if (a.r === b.r) {
        if (on(a.p, a.q, b.p) || on(a.p, a.q, b.q) || on(b.p, b.q, a.p) || on(b.p, b.q, a.q)) return false;
      } else if (
        !side(a.p, a.q, b.p) &&
        !side(a.p, a.q, b.q) &&
        (Math.min(a.max, b.max) > Math.max(a.x, b.x) || Math.min(a.top, b.top) > Math.max(a.y, b.y))
      )
        return false;
    }
  }
  for (const p of polys) for (const q of polys) if (q !== p && interior(q, p[0][0])) return false;
  return true;
}
function distance(lines, a, b) {
  let d = Infinity;
  for (const path of lines)
    for (let j = 1; j < path.length; j++) {
      const p = path[j - 1],
        q = path[j];
      if (crosses(a, b, p, q)) return 0;
      d = Math.min(d, squared(a, p, q), squared(b, p, q), squared(p, a, b), squared(q, a, b));
    }
  return Math.sqrt(d);
}
function drawing(a, b, radius) {
  const heading = Math.atan2(b[1] - a[1], b[0] - a[0]),
    ring = [];
  for (const [n, point] of [b, a].entries())
    for (let i = 0; i <= 32; i++) {
      const theta = heading + Math.PI * (n - 0.5 + i / 32);
      ring.push([point[0] + radius * Math.cos(theta), point[1] + radius * Math.sin(theta)]);
    }
  ring.push(ring[0].slice());
  return ring;
}
function freeze(list) {
  return Object.freeze(list.map((item) => (Array.isArray(item) ? freeze(item) : item)));
}
function extent(lines) {
  let l = Infinity,
    d = Infinity,
    r = -Infinity,
    u = -Infinity;
  for (const line of lines)
    for (const [x, y] of line) {
      l = Math.min(x, l);
      d = Math.min(y, d);
      r = Math.max(x, r);
      u = Math.max(y, u);
    }
  return [l, d, r, u];
}
function keys([l, d, r, u], step) {
  const [x0, y0, x1, y1] = [l, d, r, u].map((v) => Math.floor(v / step));
  if (![x0, y0, x1, y1].every(Number.isSafeInteger) || (x1 - x0 + 1) * (y1 - y0 + 1) > LIMIT)
    throw RangeError("Tile budget exceeded");
  const result = [];
  for (let x = x0; x <= x1; x++) for (let y = y0; y <= y1; y++) result.push(x + "," + y);
  return result;
}
export function footprintIndex({ frame, version, outline, features, tileSizeM = 1000 }) {
  if (
    !name(frame) ||
    /^(WGS ?84|EPSG:4326)$/i.test(frame) ||
    !name(version) ||
    !Number.isFinite(tileSizeM) ||
    tileSizeM <= 0
  )
    throw RangeError("Expected a versioned metric frame");
  const tiles = new Map(),
    ids = new Set(),
    changes = new Map(),
    problems = [];
  let generation = 0,
    issued = new WeakSet(),
    refs = 0;
  const survey = valid([[outline]]) ? freeze(outline) : null;
  if (!survey) problems.push("Invalid coverage outline");
  if (!Array.isArray(features)) problems.push("Missing layer");
  else
    for (const item of features) {
      const { id, version, source, paths, polygons } = item ?? {};
      const lines = Array.isArray(paths) && paths.length > 0,
        areas = Array.isArray(polygons) && polygons.length > 0;
      if (
        !name(id) ||
        ids.has(id) ||
        !name(version) ||
        !name(source) ||
        lines === areas ||
        (lines ? !paths.every((p) => coordinateList(p, false)) : !valid(polygons))
      ) {
        problems.push("Invalid or duplicate feature " + String(id));
        continue;
      }
      ids.add(id);
      const record = {
        id,
        version,
        source,
        ...(areas ? { polygons: freeze(polygons) } : { paths: freeze(paths) }),
      };
      for (const shape of areas ? record.polygons : [record.paths]) {
        const bounds = extent(shape);
        for (const key of keys(bounds, tileSizeM)) {
          if (++refs > LIMIT * 10) throw RangeError("Index budget exceeded");
          if (!tiles.has(key)) tiles.set(key, new Set());
          tiles.get(key).add(record);
        }
      }
    }
  return {
    current(result) {
      return issued.has(result) && result.generation === generation;
    },
    replaceTile(key, replacement) {
      if (!/^-?\d+,-?\d+$/.test(key) || !(replacement === null || name(replacement)))
        throw RangeError("Invalid tile");
      if (replacement === version) changes.delete(key);
      else changes.set(key, replacement);
      generation++;
      issued = new WeakSet();
    },
    query({ frame: input, start: a, end: b = a, radiusM = 0, driftM = 0, uncertaintyM = 0, bufferM = 0 }) {
      if (
        input !== frame ||
        !good(a) ||
        !good(b) ||
        ![radiusM, driftM, uncertaintyM, bufferM].every((v) => Number.isFinite(v) && v >= 0 && v <= 1e9)
      )
        throw RangeError("Invalid metric sweep");
      const radius = radiusM + driftM + uncertaintyM,
        reach = radius + bufferM;
      const [l, d, r, u] = extent([[a, b]]),
        margin = reach + EPS;
      const selected = keys([l - margin, d - margin, r + margin, u + margin], tileSizeM);
      const diagnostics = problems.slice(),
        features = new Set();
      if (survey && (contains(survey, a) !== 1 || distance([survey], a, b) <= margin))
        diagnostics.push("Survey edge");
      for (const key of selected) {
        if (changes.has(key))
          diagnostics.push((changes.get(key) === null ? "Missing tile " : "Stale tile ") + key);
        for (const feature of tiles.get(key) ?? []) features.add(feature);
      }
      const hits = [];
      for (const feature of features) {
        const area = feature.polygons;
        const inside = !!area?.some((poly) => interior(poly, a) || interior(poly, b));
        const metres = inside ? 0 : distance(area ? area.flat() : feature.paths, a, b);
        if (metres > margin) continue;
        const relation = inside || metres < reach - EPS ? "overlap" : "touch";
        hits.push({ ...feature, distanceM: metres, relation });
      }
      hits.sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
      const result = {
        frame,
        version,
        generation,
        coverage: diagnostics.length ? "unknown" : "complete",
        diagnostics,
        hits,
        ring: drawing(a, b, radius),
        tiles: selected,
      };
      issued.add(result);
      return result;
    },
  };
}
