// Directed, piecewise linear maps in one local metre frame.
function requireValue(ok, reason = "Invalid reference") {
  if (!ok) throw new RangeError(reason);
}
const id = (v) => typeof v === "string" && v.trim().length > 0;
const finite = Number.isFinite;
const range = (a, b) => [Math.min(a, b), Math.max(a, b)];
const between = (x, a, b) => x >= Math.min(a, b) && x <= Math.max(a, b);
const lerp = (x, a, b, c, d) => c + ((x - a) * (d - c)) / (b - a);
const byId = (a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
const validRange = ([a, b]) => finite(a) && finite(b) && a !== b && Math.min(a, b) >= 0;
function edgeAt(axis, x) {
  const increasing = axis[0] < axis.at(-1);
  let i = 0,
    j = axis.length - 1;
  while (j - i > 1) {
    const k = (i + j) >> 1;
    if (increasing ? axis[k] <= x : axis[k] >= x) i = k;
    else j = k;
  }
  return i;
}
function line(ref, frame) {
  requireValue(
    id(frame) &&
      frame !== "WGS84" &&
      frame === ref.frame &&
      id(ref.version) &&
      id(ref.id) &&
      ref.xy.length >= 2,
    "Invalid frame or version",
  );
  const m = [0];
  for (let i = 0; i < ref.xy.length; i++) {
    const p = ref.xy[i],
      a = ref.xy[i - 1];
    requireValue(p.length === 2 && p.every(finite));
    if (i) m.push(m[i - 1] + Math.hypot(p[0] - a[0], p[1] - a[1]));
  }
  const length = m.at(-1);
  requireValue(finite(length) && length > 0);
  const at = (x) => {
    if (x >= length) return ref.xy.at(-1);
    const i = edgeAt(m, x);
    return ref.xy[i].map((v, d) => lerp(x, m[i], m[i + 1], v, ref.xy[i + 1][d]));
  };
  return { ...ref, length, at, m };
}
function nearby(target, point, radiusM) {
  const hits = [];
  for (let i = 1; i < target.xy.length; i++) {
    const [x, y] = target.xy[i - 1],
      dx = target.xy[i][0] - x,
      dy = target.xy[i][1] - y;
    const size = target.m[i] - target.m[i - 1];
    if (!size) continue;
    const t = Math.min(1, Math.max(0, ((point[0] - x) * dx + (point[1] - y) * dy) / (size * size)));
    const residualM = Math.hypot(point[0] - x - t * dx, point[1] - y - t * dy);
    if (residualM <= radiusM) hits.push({ targetM: target.m[i - 1] + size * t, residualM });
  }
  return hits.sort((a, b) => a.residualM - b.residualM || a.targetM - b.targetM);
}
export function correspondLines(
  source,
  targets,
  { stepM, radiusM, ambiguityM = 0.5, maxJumpM = 2 * stepM, maxWork = 2000000, maxRuns = 1000, signal },
) {
  signal?.throwIfAborted();
  requireValue(
    [radiusM, ambiguityM, stepM, maxJumpM].every((x) => finite(x) && x >= 0) &&
      stepM > 0 &&
      maxJumpM > 0 &&
      [maxWork, maxRuns].every((n) => Number.isSafeInteger(n) && n > 0),
    "Invalid limits",
  );
  const src = line(source, source.frame),
    n = Math.ceil(src.length / stepM);
  const work = targets.reduce((s, t) => s + t.xy.length, 0) * (n + 1);
  requireValue(
    work <= maxWork && new Set(targets.map((t) => t.id)).size === targets.length,
    "Duplicate target or work limit",
  );
  const spacingM = src.length / n,
    runs = [],
    excluded = [];
  for (const target of [...targets].sort(byId)) {
    const dst = line(target, src.frame);
    if (src.level != null && dst.level != null && src.level !== dst.level) {
      excluded.push(dst.id);
      continue;
    }
    let samples = [],
      direction;
    function flush() {
      if (samples.length > 1) {
        requireValue(runs.length < maxRuns, "Run limit");
        const first = samples[0],
          last = samples.at(-1);
        const distances = samples.map((s) => s.residualM).sort((a, b) => a - b);
        const middle = (distances.length - 1) / 2;
        const from = [first.sourceM, last.sourceM],
          to = [first.targetM, last.targetM];
        runs.push({
          source: src.id,
          target: dst.id,
          frame: src.frame,
          versions: [src.version, dst.version],
          from,
          to,
          fractions: to.map((v) => v / dst.length),
          direction,
          coverage: (last.sourceM - first.sourceM) / src.length,
          maxM: distances.at(-1),
          medianM: (distances[Math.floor(middle)] + distances[Math.ceil(middle)]) / 2,
          ambiguous: samples.some((s) => s.alternative),
          samples,
          spacingM,
        });
      }
      samples = [];
      direction = undefined;
    }
    for (let i = 0; i <= n; i++) {
      signal?.throwIfAborted();
      const sourceM = i === n ? src.length : i * spacingM;
      const hits = nearby(dst, src.at(sourceM), radiusM),
        hit = hits[0];
      if (!hit) {
        flush();
        continue;
      }
      const alternative = hits.find(
        (h) => h.residualM <= hit.residualM + ambiguityM && Math.abs(h.targetM - hit.targetM) > maxJumpM,
      );
      const previous = samples.at(-1);
      if (previous) {
        const delta = hit.targetM - previous.targetM;
        if (
          Math.abs(delta) > maxJumpM ||
          Math.abs(delta) < 1e-9 ||
          (direction && Math.sign(delta) !== direction)
        )
          flush();
        else direction = Math.sign(delta);
      }
      samples.push({ sourceM, ...hit, alternative: alternative ?? null });
    }
    flush();
  }
  return { runs, excluded, work };
}

export function transferCrossing(hit, spans, { uncertaintyM, nearM = 0 } = {}) {
  requireValue(
    id(hit.source) &&
      id(hit.visit) &&
      id(hit.frame) &&
      hit.frame !== "WGS84" &&
      finite(hit.atM) &&
      hit.atM >= 0 &&
      (uncertaintyM == null || (finite(uncertaintyM) && uncertaintyM >= 0)) &&
      finite(nearM) &&
      nearM >= 0,
  );
  const candidates = [];
  for (const s of spans) {
    requireValue(
      hit.frame === s.frame &&
        id(s.target) &&
        id(s.targetVisit) &&
        validRange(s.from) &&
        validRange(s.to) &&
        finite(s.lateralM),
      "Invalid matched span or frame",
    );
    if (s.source !== hit.source || s.visit !== hit.visit) continue;
    const [a, b] = s.from,
      [c, d] = s.to;
    const t = lerp(hit.atM, a, b, c, d),
      [lo, hi] = range(c, d);
    const overshootM = t - Math.min(hi, Math.max(lo, t));
    const margin = uncertaintyM * Math.abs((d - c) / (b - a));
    const state =
      uncertaintyM == null
        ? "unknown"
        : !overshootM
          ? "within"
          : Math.abs(overshootM) <= nearM + margin
            ? "nearEnd"
            : "outside";
    candidates.push({
      target: s.target,
      visit: s.targetVisit,
      lateralM: s.lateralM,
      overshootM,
      state,
      interval: state === "within" ? [Math.max(lo, t - margin), Math.min(hi, t + margin)] : null,
    });
  }
  const supported = candidates.filter((c) => c.state !== "outside");
  const state =
    uncertaintyM == null || !candidates.length
      ? "unknown"
      : supported.length > 1
        ? "ambiguous"
        : (supported[0]?.state ?? "outside");
  return { source: hit.source, visit: hit.visit, state, candidates };
}

function station(v, f) {
  const [a, b] = v.fractions;
  if (a < b ? f <= a : f >= a) return 0;
  if (a < b ? f >= b : f <= b) return v.length;
  const axis = v.vertexFractions;
  if (!axis) return lerp(f, a, b, 0, v.length);
  const i = edgeAt(axis, f);
  return lerp(f, axis[i], axis[i + 1], v.m[i], v.m[i + 1]);
}

// A span is linear in source fraction. Without calibration it's also linear in metres.
function driftSpan(v, fractions) {
  const metres = fractions.map((f) => station(v, f));
  const axis = v.vertexFractions ?? v.m;
  const [start, end] = v.vertexFractions ? fractions : metres;
  return {
    metres,
    at(t) {
      const x = t === 1 ? end : start + t * (end - start);
      return v.at(v.vertexFractions ? station(v, x) : x);
    },
    *vertices() {
      // Walk just the clipped interval, in the order of the original source fractions.
      const step = (end > start) === (axis.at(-1) > axis[0]) ? 1 : -1;
      let i = edgeAt(axis, start) + (step === 1 ? 1 : 0);
      for (; i > 0 && i < axis.length - 1; i += step) {
        const t = (axis[i] - start) / (end - start);
        if (t >= 1) break;
        if (t > 0) yield t;
      }
    },
  };
}

// Merge the three ordered streams without allocating the full set before checking the budget.
function* driftSamples(n, source, target, includeVertices) {
  const left = source.vertices(),
    right = target.vertices();
  let a = includeVertices ? left.next().value : undefined,
    b = includeVertices ? right.next().value : undefined;
  for (let i = 0; i <= n; ) {
    const t = Math.min(i / n, a ?? Infinity, b ?? Infinity);
    // Mapping a breakpoint to [0, 1] from the other end can round it differently.
    const limit = t + 8 * Number.EPSILON;
    if (i / n <= limit) yield i++ / n;
    else yield t;
    while (a <= limit) a = left.next().value;
    while (b <= limit) b = right.next().value;
  }
}

export function planEdits(
  previous,
  next,
  edits,
  { matches = [], maxDriftM, stepM = 10, includeVertices = false, signal, maxSamples = 100000 },
) {
  signal?.throwIfAborted();
  requireValue(
    previous.units === "m" &&
      next.units === "m" &&
      previous.frame === next.frame &&
      id(previous.version) &&
      id(next.version) &&
      finite(maxDriftM) &&
      maxDriftM >= 0 &&
      finite(stepM) &&
      stepM > 0 &&
      typeof includeVertices === "boolean" &&
      Number.isSafeInteger(maxSamples) &&
      maxSamples > 0,
    "Invalid versions, frames, units or limits",
  );
  function visits(revision) {
    const seen = new Set();
    return revision.visits.map((v, index) => {
      requireValue(
        id(v.source) && !seen.has(v.id) && validRange(v.fractions) && Math.max(...v.fractions) <= 1,
      );
      seen.add(v.id);
      const visit = line({ ...v, version: revision.version, frame: revision.frame }, revision.frame);
      const axis = v.vertexFractions;
      if (axis !== undefined) {
        const [a, b] = v.fractions;
        requireValue(
          Array.isArray(axis) && axis.length === v.xy.length && axis[0] === a && axis.at(-1) === b,
          "Invalid vertex fractions",
        );
        for (let i = 1; i < axis.length; i++) {
          const direction = visit.m[i] === visit.m[i - 1] ? 0 : Math.sign(b - a);
          requireValue(
            finite(axis[i]) && Math.sign(axis[i] - axis[i - 1]) === direction,
            "Invalid vertex fractions",
          );
        }
      }
      return { ...visit, index };
    });
  }
  const old = visits(previous),
    current = visits(next);
  for (const m of matches)
    requireValue(
      m.accepted === true &&
        id(m.source) &&
        id(m.target) &&
        validRange(m.from) &&
        validRange(m.to) &&
        Math.max(...m.from, ...m.to) <= 1,
      "Expected reviewed correspondence",
    );
  let count = 0;
  return edits.map((edit) => {
    signal?.throwIfAborted();
    requireValue(
      id(edit.id) &&
        ["physical", "visit"].includes(edit.scope) &&
        validRange(edit.fractions) &&
        Math.max(...edit.fractions) <= 1,
    );
    const [start, end] = range(...edit.fractions);
    const original = old.find((v) => v.id === edit.visit && v.source === edit.source);
    const conflicts = new Set(),
      pieces = [];
    const result = (covered) => ({
      id: edit.id,
      pieces,
      coverage: covered,
      conflicts: [...conflicts],
      accepted: !conflicts.size,
    });
    if (!original || ![start, end].every((x) => between(x, ...original.fractions))) {
      conflicts.add("source");
      return result(0);
    }
    const maps = matches.filter((m) => m.source === edit.source);
    if (!maps.length) maps.push({ target: edit.source, from: [0, 1], to: [0, 1] });
    for (const v of current)
      for (const m of maps) {
        if (v.source !== m.target || (edit.targets && !edit.targets.includes(v.id))) continue;
        const back = v.fractions.map((f) => lerp(f, ...m.to, ...m.from));
        const a = Math.max(start, Math.min(...back), Math.min(...m.from)),
          b = Math.min(end, Math.max(...back), Math.max(...m.from));
        if (b <= a) continue;
        const source = driftSpan(original, [a, b]),
          target = driftSpan(v, [a, b].map((f) => lerp(f, ...m.from, ...m.to)));
        const from = source.metres,
          to = target.metres;
        const direction = Math.sign((to[1] - to[0]) * (from[1] - from[0]));
        if (edit.keepDirection && direction < 0) conflicts.add("direction");
        if (original.level !== v.level) conflicts.add("level");
        for (const key of edit.locks ?? [])
          if (original.attributes?.[key] === undefined || original.attributes[key] !== v.attributes?.[key])
            conflicts.add("locked:" + key);
        const n = Math.max(
          1,
          Math.ceil(Math.max(Math.abs(from[1] - from[0]), Math.abs(to[1] - to[0])) / stepM),
        );
        requireValue(count + n + 1 <= maxSamples, "Sample limit");
        const driftM = [];
        for (const t of driftSamples(n, source, target, includeVertices)) {
          signal?.throwIfAborted();
          requireValue(++count <= maxSamples, "Sample limit");
          const [x, y] = source.at(t),
            [u, w] = target.at(t);
          const d = Math.hypot(x - u, y - w);
          driftM.push(d);
          if (d > maxDriftM) conflicts.add("drift");
        }
        pieces.push({
          visit: v.id,
          source: v.source,
          index: v.index,
          fractions: [a, b],
          from,
          to,
          direction,
          driftM,
        });
      }
    let stop = start,
      covered = 0,
      last;
    for (const piece of [...pieces].sort((p, q) => p.fractions[0] - q.fractions[0])) {
      const [a, b] = piece.fractions;
      if (a > stop + 1e-10) conflicts.add("gap");
      if (edit.scope === "visit" && a < stop - 1e-10) conflicts.add("ambiguous");
      const order = Math.sign(piece.to[1] - piece.to[0]);
      if (last && edit.scope === "visit") {
        const adjacent = piece.index - last.index === order;
        const same = piece.index === last.index;
        const end = order === 1 ? current[last.index].length : 0;
        const start = order === 1 ? 0 : current[piece.index].length;
        const connected = same
          ? Math.abs(last.to[1] - piece.to[0]) <= 1e-6
          : adjacent && Math.abs(last.to[1] - end) <= 1e-6 && Math.abs(piece.to[0] - start) <= 1e-6;
        if (!connected || order !== Math.sign(last.to[1] - last.to[0])) conflicts.add("order");
      }
      covered += Math.max(0, b - Math.max(stop, a));
      stop = Math.max(stop, b);
      last = piece;
    }
    if (stop < end - 1e-10) conflicts.add("gap");
    return result(covered / (end - start));
  });
}
