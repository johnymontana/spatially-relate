// Reusable metric exclusion tiles. Line segments use directed left and
// right widths with flat ends. Polygons retain their individual holes.
function check(ok) {
  if (!ok) throw RangeError("Invalid exclusion input or budget exceeded");
}
function point(p) {
  check(p?.length === 2 && p.every((v) => Number.isFinite(v) && Math.abs(v) <= 1e9));
  return p;
}
function vertical(v) {
  check(v.level == null || Number.isSafeInteger(v.level));
  if (v.height != null) {
    point(v.height);
    check(v.height[0] <= v.height[1]);
  }
}
function separation(a, b) {
  const tests = [];
  if (a.level != null && b.level != null) tests.push(a.level !== b.level);
  if (a.height && b.height) tests.push(a.height[0] > b.height[1] || a.height[1] < b.height[0]);
  if (!tests.length) return "unknown";
  if (tests.every(Boolean)) return "separate";
  return tests.some(Boolean) ? "conflict" : "overlap";
}
function squared(p, a, b) {
  const dx = b[0] - a[0],
    dy = b[1] - a[1],
    n = dx * dx + dy * dy;
  const t = n ? Math.max(0, Math.min(1, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / n)) : 0;
  return (p[0] - a[0] - dx * t) ** 2 + (p[1] - a[1] - dy * t) ** 2;
}
function side(a, b, c) {
  return (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
}
function contact(rings, a, b, r2) {
  let inside = false;
  for (const ring of rings)
    for (let i = 1; i < ring.length; i++) {
      const p = ring[i - 1],
        q = ring[i];
      if (p[1] > a[1] !== q[1] > a[1] && a[0] < p[0] + ((q[0] - p[0]) * (a[1] - p[1])) / (q[1] - p[1]))
        inside = !inside;
      if (side(a, b, p) * side(a, b, q) < 0 && side(p, q, a) * side(p, q, b) < 0) return true;
      if (Math.min(squared(a, p, q), squared(b, p, q), squared(p, a, b), squared(q, a, b)) <= r2) return true;
    }
  return inside;
}
function* strips(coords, left, right) {
  check([left, right].every((n) => Number.isFinite(n) && n >= 0) && coords.length >= 2);

  for (let i = 1; i < coords.length; i++) {
    const a = point(coords[i - 1]),
      b = point(coords[i]),
      dx = b[0] - a[0],
      dy = b[1] - a[1],
      length = Math.hypot(dx, dy);
    check(length > 0);
    const at = (p, r) => [p[0] - (dy * r) / length, p[1] + (dx * r) / length];
    yield [[at(a, left), at(b, left), at(b, -right), at(a, -right), at(a, left)]];
  }
}
export function exclusionIndex(
  features,
  { frame, tileSizeM = 50, maxBytes = 32 * 1024 * 1024, maxCells = 100000, maxTests = 1000000, signal },
) {
  check(
    frame?.trim() &&
      frame !== "WGS84" &&
      Number.isFinite(tileSizeM) &&
      tileSizeM > 0 &&
      [maxBytes, maxCells, maxTests].every((n) => Number.isSafeInteger(n) && n > 0),
  );
  const tiles = new Map(),
    ids = new Set();
  let used = 0;
  function reserve(n) {
    used += n;
    check(used <= maxBytes);
  }
  function cells(minX, minY, maxX, maxY, visit) {
    const [l, t, r, b] = [minX, minY, maxX, maxY].map((v) => Math.floor(v / tileSizeM));
    check([l, t, r, b].every(Number.isSafeInteger) && (r - l + 1) * (b - t + 1) <= maxCells);
    for (let j = t; j <= b; j++) for (let i = l; i <= r; i++) visit(i + "," + j);
  }
  for (const f of features) {
    signal?.throwIfAborted();
    check(
      f.frame === frame &&
        f.id?.trim() &&
        !ids.has(f.id) &&
        f.kind?.trim() &&
        f.source?.trim() &&
        Number.isFinite(f.priority),
    );
    ids.add(f.id);
    vertical(f);
    const { type, coordinates } = f.geometry;
    reserve(256 + 2 * (f.id.length + f.kind.length + f.source.length));
    check(type === "LineString" || type === "Polygon" || type === "MultiPolygon");
    if (type === "LineString") check(coordinates.length * 160 <= maxBytes - used);
    const shapes =
      type === "LineString"
        ? strips(coordinates, f.leftM, f.rightM)
        : type === "Polygon"
          ? [coordinates]
          : coordinates;
    if (type !== "LineString") check(shapes.length);
    for (const shape of shapes) {
      let minX = Infinity,
        minY = Infinity,
        maxX = -Infinity,
        maxY = -Infinity,
        vertices = 0;
      check(shape.length);
      const rings = shape.map((ring) => {
        reserve(64 + 64 * ring.length);
        vertices += ring.length;
        check(ring.length >= 4 && ring[0].every((n, k) => n === ring.at(-1)[k]));
        return ring.map((p) => {
          const [x, y] = point(p);
          minX = Math.min(x, minX);
          minY = Math.min(y, minY);
          maxX = Math.max(x, maxX);
          maxY = Math.max(y, maxY);
          return [x, y];
        });
      });
      const item = {
        id: f.id,
        kind: f.kind,
        source: f.source,
        priority: f.priority,
        level: f.level,
        height: f.height?.slice(),
        rings,
        vertices,
      };
      cells(minX, minY, maxX, maxY, (key) => {
        if (!tiles.has(key)) {
          reserve(160);
          check(tiles.size < maxCells);
          tiles.set(key, []);
        }
        reserve(16);
        tiles.get(key).push(item);
      });
    }
  }
  return {
    cells: tiles.size,
    estimatedBytes: used,
    query(batch, { signal, debug = false } = {}) {
      check(batch.length <= maxTests);
      let tests = 0,
        retained = used + batch.length * 256,
        peakBytes = retained;
      check(peakBytes <= maxBytes);
      const results = batch.map((q) => {
        signal?.throwIfAborted();
        const a = point(q.start),
          b = point(q.end ?? a),
          r = q.radiusM ?? 0;
        check(q.frame === frame && Number.isFinite(r) && r >= 0);
        vertical(q);
        const candidates = new Set(),
          keys = [];
        cells(
          Math.min(a[0], b[0]) - r,
          Math.min(a[1], b[1]) - r,
          Math.max(a[0], b[0]) + r,
          Math.max(a[1], b[1]) + r,
          (key) => {
            if (debug) {
              retained += 96;
              check(retained <= maxBytes);
              keys.push(key);
            }
            for (const item of tiles.get(key) ?? []) {
              candidates.add(item);
              // Include the transient hit map and sorted output.
              check(retained + candidates.size * 256 <= maxBytes);
            }
          },
        );
        peakBytes = Math.max(peakBytes, retained + candidates.size * 256);
        check(peakBytes <= maxBytes);
        const blocked = new Map();
        for (const item of candidates) {
          const reason = separation(q, item);
          if (reason === "separate" || blocked.has(item.id)) continue;
          tests += item.vertices;
          check(tests <= maxTests);
          if (contact(item.rings, a, b, r * r)) {
            const { id, kind, source, priority } = item;
            blocked.set(id, { id, kind, source, priority, reason, ambiguous: reason !== "overlap" });
          }
        }
        const hits = [...blocked.values()].sort((a, b) => b.priority - a.priority || (a.id < b.id ? -1 : 1));
        return { blocker: hits[0] ?? null, candidates: candidates.size, ...(debug ? { cells: keys } : {}) };
      });
      return { results, tests, peakBytes, blocked: Uint8Array.from(results, (r) => +!!r.blocker) };
    },
  };
}
