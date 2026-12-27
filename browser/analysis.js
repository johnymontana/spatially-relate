// Offline helpers. No implicit projection, graph ownership or application weights.
const check = (condition, message) => {
  if (!condition) throw new RangeError(message);
};
const nonnegative = (n) => Number.isFinite(n) && n >= 0;
const fraction = (n) => nonnegative(n) && n <= 1;
const name = (s) => typeof s === "string" && s.trim().length > 0;
const compare = (a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
function keyed(rows) {
  const map = new Map();
  for (const row of rows) {
    check(name(row.id) && !map.has(row.id), "Missing or duplicate id: " + row.id);
    map.set(row.id, row);
  }
  return map;
}
export function measureAxis(horizontal, driven) {
  const xy = Array.from(horizontal),
    z = Array.from(driven);
  check(
    xy.length >= 2 && xy.length === z.length && xy[0] === 0 && z[0] === 0 && xy.at(-1) > 0,
    "Invalid axes",
  );
  for (let i = 1; i < xy.length; i++)
    check(
      [xy, z].every((axis) => Number.isFinite(axis[i]) && axis[i] >= axis[i - 1]) &&
        (xy[i] === xy[i - 1]) === (z[i] === z[i - 1]),
      "Axes must advance together",
    );
  function at(edge, t) {
    check(
      Number.isInteger(edge) && edge >= 0 && edge < xy.length - 1 && fraction(t),
      "Invalid edge or fraction",
    );
    const interpolate = (a) => (t === 1 ? a[edge + 1] : a[edge] + t * (a[edge + 1] - a[edge]));
    return { edge, edgeFraction: t, horizontalM: interpolate(xy), drivenM: interpolate(z) };
  }
  function locate(axis, m) {
    check(nonnegative(m) && m <= axis.at(-1), "Station outside axis");
    let lo = 0,
      hi = axis.length - 1;
    // Upper bound for right ownership, lower bound at the exact finish.
    while (hi - lo > 1) {
      const mid = (lo + hi) >> 1;
      if (axis[mid] <= m && axis[mid] < axis.at(-1)) lo = mid;
      else hi = mid;
    }
    return at(lo, (m - axis[lo]) / (axis[hi] - axis[lo]));
  }
  const forward = (m) => locate(xy, m),
    inverse = (m) => locate(z, m);
  return {
    at,
    forward,
    inverse,
    interval: ({ startM, endM }) => ({ start: forward(startM), end: forward(endM) }),
    stations: (values) => Array.from(values, (m) => inverse(m).horizontalM),
  };
}

// Compare adjacent hits in traversal order, before ranking by preferred
// station. A right angle or a turn back starts a separate choice.
function picks(visits) {
  function adjacent(a, b) {
    if (!a || !b || a.component !== b.component || a.level !== b.level || b.edge !== a.edge + 1)
      return false;
    const turn = Math.abs(a.headingDeg - b.headingDeg);
    return turn < 90 || turn > 270;
  }
  const result = [];
  for (let i = 0; i < visits.length; ) {
    const first = visits[i], before = visits[i - 1];
    // An equal-residual plateau has one representative at its first station.
    while (adjacent(visits[i], visits[i + 1]) && visits[i + 1].residualM === first.residualM) i++;
    const last = visits[i], after = visits[++i];
    if ((!adjacent(before, first) || before.residualM > first.residualM) &&
        (!adjacent(last, after) || after.residualM > first.residualM)) result.push(first);
  }
  return result;
}

// The exhaustive projection contains an endpoint for every adjacent edge
// whose minimum is clamped. Reject it when a neighbouring edge descends.
export function projectionVisits(line, point, candidates, { preferredM, toleranceM = 1e-7, mode = "all" } = {}) {
  check(mode === "all" || mode === "pick", "Invalid projection mode");
  check(
    name(line.frame) &&
      line.frame !== "WGS84" &&
      point.every(Number.isFinite) &&
      nonnegative(toleranceM) &&
      (preferredM === undefined || nonnegative(preferredM)),
    "Expected local metric point",
  );
  const parts =
    line.geometry.type === "LineString" ? [line.geometry.coordinates] : line.geometry.coordinates;
  let count = 0;
  const bases = parts.map((p) => {
    const base = count;
    count += p.length - 1;
    return base;
  });
  const visits = candidates
    .filter((hit) => {
      const { component, edge, edgeFraction: t, level } = hit,
        coordinates = parts[component];
      check(coordinates?.[edge + 1] && fraction(t) && nonnegative(hit.distanceM), "Invalid projection");
      if (mode === "pick")
        check(nonnegative(hit.residualM) && Number.isFinite(hit.headingDeg), "Invalid projection");
      if (t > 0 && t < 1) return true;
      const vertex = edge + t,
        p = coordinates[vertex];
      for (const sign of [-1, 1]) {
        for (let i = vertex + sign; coordinates[i]; i += sign) {
          const j = bases[component] + (sign < 0 ? i : i - 1);
          if ((line.levels?.[j] ?? null) !== level) break;
          const dx = coordinates[i][0] - p[0],
            dy = coordinates[i][1] - p[1],
            len = Math.hypot(dx, dy);
          if (!len) continue;
          if (((point[0] - p[0]) * dx + (point[1] - p[1]) * dy) / len > toleranceM) return false;
          break;
        }
      }
      return true;
    })
    .sort((a, b) => a.component - b.component || a.distanceM - b.distanceM || a.edge - b.edge);
  const unique = visits.filter((v, i) => {
    const p = visits[i - 1];
    return (
      !p ||
      v.component !== p.component ||
      v.level !== p.level ||
      v.edge - p.edge > 1 ||
      v.distanceM - p.distanceM > toleranceM
    );
  });
  const choices = mode === "pick" ? picks(unique) : unique;
  const rank = (v) => (preferredM == null ? v.residualM : Math.abs(v.distanceM - preferredM));
  return { visits: choices, active: choices.reduce((a, b) => (!a || rank(b) < rank(a) ? b : a), null) };
}

export function resolveObservations(
  visits,
  observations,
  { map = (o) => o.value, priority = (o) => o.priority ?? 0, resolve, fallback } = {},
) {
  const ids = keyed(observations),
    byVisit = keyed(visits),
    units = new Map(),
    done = new Set();
  function validate(o, path) {
    if (done.has(o.id)) return;
    check(!path.includes(o.id), "Dependency cycle: " + [...path, o.id].join(" -> "));
    for (const id of o.dependencies ?? []) {
      check(ids.has(id), "Unknown dependency: " + o.id + " -> " + id);
      validate(ids.get(id), [...path, o.id]);
    }
    done.add(o.id);
  }
  const events = new Map(),
    fields = new Set();
  for (const o of observations) {
    validate(o, []);
    const visit = byVisit.get(o.visit);
    check(
      visit && name(o.field) && nonnegative(o.startM) && o.startM < o.endM && o.endM <= visit.lengthM,
      "Invalid observation " + o.id,
    );
    if (o.units != null) {
      check(!units.has(o.field) || units.get(o.field) === o.units, "Contradictory units at " + o.id);
      units.set(o.field, o.units);
    }
    fields.add(o.field);
    const key = JSON.stringify([o.visit, o.field]);
    if (!events.has(key)) events.set(key, []);
    const score = priority(o);
    check(Number.isFinite(score), "Invalid priority " + o.id);
    const candidate = { ...o, mapped: map(o), score };
    events.get(key).push({ m: o.startM, add: true, candidate }, { m: o.endM, add: false, candidate });
  }
  return visits.flatMap((visit) => {
    check(nonnegative(visit.lengthM) && visit.lengthM > 0, "Invalid visit " + visit.id);
    return [...fields].sort().map((field) => {
      const queue = events.get(JSON.stringify([visit.id, field])) ?? [];
      queue.sort((a, b) => a.m - b.m);
      const active = new Map(),
        pieces = [],
        quality = new Map();
      let coveredM = 0,
        startM = 0;
      for (let i = 0; startM < visit.lengthM;) {
        while (queue[i]?.m === startM) {
          const { candidate, add } = queue[i++];
          if (add) active.set(candidate.id, candidate);
          else active.delete(candidate.id);
        }
        const endM = queue[i]?.m ?? visit.lengthM;
        const rows = [...active.values()].sort((a, b) => b.score - a.score || compare(a, b));
        const eligible = rows.filter((row) => row.mapped !== undefined);
        const best = eligible.filter((row) => row.score === eligible[0].score);
        const conflict = best.some((row) => !Object.is(row.mapped, best[0].mapped));
        const winner = conflict ? resolve?.(best) : best[0]?.id;
        const chosen = best.find((row) => row.id === winner);
        check(!winner || chosen, "Resolution must choose a leading ID");
        const state = chosen
          ? chosen.mapped === false
            ? "negative"
            : "selected"
          : conflict
            ? "conflict"
            : rows.length
              ? "unsupported"
              : "missing";
        const key = chosen?.quality ?? state;
        quality.set(key, (quality.get(key) ?? 0) + endM - startM);
        if (chosen) coveredM += endM - startM;
        pieces.push({
          startM,
          endM,
          state,
          selected: chosen?.id ?? null,
          value: chosen ? chosen.mapped : fallback?.(state, visit, field),
          observations: rows,
        });
        startM = endM;
      }
      return {
        visit: visit.id,
        field,
        pieces,
        coveredM,
        gapM: visit.lengthM - coveredM,
        qualityM: Object.fromEntries(quality),
      };
    });
  });
}

// Convert source fractions to physical metres once, independently of cost.
function union(intervals) {
  const result = [];
  for (const [lo, hi] of intervals.sort((a, b) => a[0] - b[0])) {
    const last = result.at(-1);
    if (last && last[1] >= lo) last[1] = Math.max(last[1], hi);
    else result.push([lo, hi]);
  }
  return result;
}
function common(a, b) {
  const out = [];
  for (let i = 0, j = 0; i < a.length && j < b.length;) {
    const left = Math.max(a[i][0], b[j][0]),
      right = Math.min(a[i][1], b[j][1]);
    if (left < right) out.push([left, right]);
    if (a[i][1] < b[j][1]) i++;
    else j++;
  }
  return out;
}
const length = (intervals) => intervals.reduce((n, [a, b]) => n + b - a, 0);
export function diverseRoutes(
  candidates,
  { count = 3, maxShare = 0.8, minUniqueM = 0, maxCandidates = 512 } = {},
) {
  check(
    Number.isInteger(count) &&
      count > 0 &&
      fraction(maxShare) &&
      nonnegative(minUniqueM) &&
      Number.isInteger(maxCandidates) &&
      maxCandidates > 0 &&
      maxCandidates <= 512 &&
      candidates.length <= maxCandidates,
    "Route budget or thresholds",
  );
  keyed(candidates);
  const sizes = new Map();
  let edges = 0;
  const routes = candidates
    .map(({ id, score, spans }) => {
      check(
        Number.isFinite(score) && spans.length && (edges += spans.length) <= 100000,
        "Invalid score or span budget",
      );
      const links = new Map();
      for (const { key, level, start, end, lengthM, locked } of spans) {
        const k = JSON.stringify([key, level]);
        check(
          name(key) &&
            fraction(start) &&
            fraction(end) &&
            start !== end &&
            nonnegative(lengthM) &&
            lengthM > 0 &&
            (!sizes.has(k) || sizes.get(k) === lengthM),
          "Invalid physical span " + key,
        );
        sizes.set(k, lengthM);
        if (!links.has(k)) links.set(k, { all: [], locks: [] });
        const link = links.get(k),
          range = [Math.min(start, end) * lengthM, Math.max(start, end) * lengthM];
        link.all.push(range);
        if (locked) link.locks.push(range);
      }
      let metres = 0,
        lockedM = 0;
      for (const link of links.values()) {
        link.all = union(link.all);
        link.locks = union(link.locks);
        metres += length(link.all);
        lockedM += length(link.locks);
      }
      return { id, score, links, metres, lockedM };
    })
    .sort((a, b) => b.score - a.score || compare(a, b));
  const matrix = routes.map((a, i) =>
    routes.map((b, j) => {
      let sharedM = 0,
        lockedM = 0;
      const [small, large] = a.links.size <= b.links.size ? [a, b] : [b, a];
      for (const [key, item] of small.links) {
        const other = large.links.get(key);
        if (!other) continue;
        sharedM += length(common(item.all, other.all));
        lockedM += length(common(item.locks, other.locks));
      }
      const shorter = Math.min(a.metres, b.metres);
      return {
        sharedM,
        lockedM,
        share: sharedM / shorter,
        optionalShare: shorter > lockedM ? (sharedM - lockedM) / (shorter - lockedM) : 1,
      };
    }),
  );
  const selected = [],
    rejected = [],
    truncated = [];
  routes.forEach((route, i) => {
    if (selected.length >= count) {
      truncated.push(route.id);
      return;
    }
    let uniqueM = 0;
    for (const [key, item] of route.links) {
      const prior = union(selected.flatMap((j) => routes[j].links.get(key)?.all ?? []));
      uniqueM += length(item.all) - length(common(item.all, prior));
    }
    if (uniqueM < minUniqueM || selected.some((j) => matrix[i][j].optionalShare > maxShare))
      rejected.push(route.id);
    else selected.push(i);
  });
  return {
    routes: routes.map(({ links, ...row }) => row),
    matrix,
    selected: selected.map((i) => routes[i].id),
    rejected,
    truncated,
  };
}

export function analyzeProfile(
  samples,
  {
    grade,
    minimumM = 0,
    bridgeM = 0,
    smoothM = 0,
    apexM = 0,
    minTurnDeg = 1,
    visits = [],
    frame = "local",
    toleranceM = 1e-7,
  } = {},
) {
  check(
    [grade, minimumM, bridgeM, smoothM, apexM, minTurnDeg, toleranceM].every(nonnegative) &&
      grade > 0 &&
      minTurnDeg <= 180 &&
      name(frame),
    "Invalid profile policy",
  );
  const rows = Array.isArray(samples)
    ? samples
    : Array.from(samples.stationM, (m, i) => ({
        m,
        x: samples.x[i],
        y: samples.y[i],
        z: samples.values[i],
        valid: !!samples.valid[i],
      })).filter((_, i) => samples.offsetM[i] === 0);
  if (!Array.isArray(samples)) {
    check(samples.band.units === "m", "Expected metre heights");
    frame = samples.band.frame;
  }
  check(rows.length > 1 && rows.length <= 100000, "Profile limit");
  const runs = [],
    turns = [],
    groups = [];
  const sources = (a, b) => visits.filter((v) => v.endM >= a && v.startM <= b).map((v) => v.id);
  let knownM = 0,
    unknownM = 0,
    group;
  for (let i = 0; i < rows.length; i++) {
    const p = rows[i],
      prev = rows[i - 1],
      continuous = prev && prev.part === p.part;
    check(
      [p.x, p.y, p.m].every(Number.isFinite) &&
        (!continuous || p.m > prev.m) &&
        (p.valid === false || Number.isFinite(p.z)),
      "Invalid sample " + i,
    );
    if (continuous) {
      if (p.valid === false || prev.valid === false) unknownM += p.m - prev.m;
      else knownM += p.m - prev.m;
    }
    if (p.valid === false) {
      group = null;
      continue;
    }
    if (!continuous || !group) {
      group = [];
      groups.push(group);
    }
    group.push(p);
  }
  function heading(a, b) {
    if (frame !== "WGS84") return Math.atan2(b.x - a.x, b.y - a.y);
    const rad = Math.PI / 180,
      dx = (b.x - a.x) * rad;
    return Math.atan2(
      Math.sin(dx) * Math.cos(b.y * rad),
      Math.cos(a.y * rad) * Math.sin(b.y * rad) - Math.sin(a.y * rad) * Math.cos(b.y * rad) * Math.cos(dx),
    );
  }
  for (const part of groups) {
    if (part.length < 2) continue;
    function height(m) {
      if (m <= part[0].m) return part[0].z;
      if (m >= part.at(-1).m) return part.at(-1).z;
      let l = 0,
        r = part.length - 1;
      while (r - l > 1) {
        const i = (l + r) >> 1;
        if (part[i].m <= m) l = i;
        else r = i;
      }
      const a = part[l],
        b = part[r];
      return a.z + ((m - a.m) * (b.z - a.z)) / (b.m - a.m);
    }
    const z = part.map((p) => (height(p.m - smoothM / 2) + height(p.m + smoothM / 2)) / 2);
    for (const direction of [1, -1]) {
      let run;
      const finish = () => {
        if (run && run.endM - run.startM + toleranceM >= minimumM)
          runs.push({ ...run, visits: sources(run.startM, run.endM) });
        run = null;
      };
      for (let i = 1; i < part.length; i++) {
        const a = part[i - 1].m,
          b = part[i].m;
        if (direction * (z[i] - z[i - 1]) < grade * (b - a) - toleranceM) continue;
        if (run && a - run.endM > bridgeM + toleranceM) finish();
        run ??= { part: part[0].part, direction, startM: a, endM: a, supportedM: 0, bridgedM: 0 };
        run.bridgedM += a - run.endM;
        run.supportedM += b - a;
        run.endM = b;
      }
      finish();
    }
    const candidates = [];
    for (let i = 1; i + 1 < part.length; i++) {
      const [a, b, c] = [part[i - 1], part[i], part[i + 1]];
      if ((a.x === b.x && a.y === b.y) || (c.x === b.x && c.y === b.y)) continue;
      const angle = heading(b, c) - heading(a, b);
      const degrees = (Math.atan2(Math.sin(angle), Math.cos(angle)) * 180) / Math.PI;
      if (Math.abs(degrees) >= minTurnDeg) candidates.push({ part: b.part, stationM: b.m, degrees });
    }
    const kept = [];
    // Strongest apex per neighbourhood. Only adjacent occupied cells can suppress a candidate.
    const cells = new Map();
    for (const turn of candidates.sort(
      (a, b) => Math.abs(b.degrees) - Math.abs(a.degrees) || a.stationM - b.stationM,
    )) {
      const k = apexM ? Math.floor(turn.stationM / apexM) : 0;
      if (apexM && [k - 1, k, k + 1].some((j) => Math.abs(cells.get(j) - turn.stationM) <= apexM)) continue;
      cells.set(k, turn.stationM);
      kept.push({ ...turn, visits: sources(turn.stationM, turn.stationM) });
    }
    turns.push(...kept.sort((a, b) => a.stationM - b.stationM));
  }
  return { knownM, unknownM, runs: runs.sort((a, b) => a.startM - b.startM), turns, toleranceM };
}
export * from "./correspondence.js";
export * from "./itinerary.js";
