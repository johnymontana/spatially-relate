// Build a query-local directed graph from caller-approved links. A key
// identifies one physical occurrence and level in a pinned snapshot.
function check(ok, reason) {
  if (!ok) throw new RangeError(reason);
}
const fraction = (n) => Number.isFinite(n) && n >= 0 && n <= 1;
const between = (f, a, b) => f >= Math.min(a, b) && f <= Math.max(a, b);
const positive = (n) => Number.isFinite(n) && n > 0;
const compare = (a, b) =>
  a.cost - b.cost ||
  a.lengthM - b.lengthM ||
  (a.signature < b.signature ? -1 : a.signature > b.signature ? 1 : 0);
const reverse = (step) =>
  step.end === undefined ? { ...step } : { ...step, start: step.end, end: step.start };
export function reverseItinerary(stops) {
  return [...stops].reverse().map(reverse);
}

export function directedItinerary(
  snapshot,
  stops,
  { version, exclude = [], minM = 0, maxM = Infinity, count = 1, maxStates = 50000, signal },
) {
  signal?.throwIfAborted();
  check(version && version === snapshot.version, "Snapshot version mismatch");
  check(
    stops.length > 0 &&
      stops.length <= 128 &&
      Number.isInteger(count) &&
      count > 0 &&
      count <= 32 &&
      Number.isInteger(maxStates) &&
      maxStates > 0 &&
      maxStates <= 1000000 &&
      Number.isFinite(minM) &&
      minM >= 0 &&
      maxM >= minM,
    "Invalid itinerary limits",
  );
  const roads = new Map(),
    graph = new Map();
  const identity = (r) => JSON.stringify([r.source, r.occurrence, r.level]);
  const node = (road, f) =>
    f === 0
      ? JSON.stringify([road.from])
      : f === 1
        ? JSON.stringify([road.to])
        : JSON.stringify([road.key, f]);
  for (const r of snapshot.roads) {
    const key = identity(r);
    check(
      typeof r.source === "string" &&
        r.source &&
        Number.isInteger(r.occurrence) &&
        Number.isInteger(r.level) &&
        [r.from, r.to].every((v) => typeof v === "string" && v) &&
        positive(r.lengthM) &&
        [r.forward, r.backward].every((c) => c == null || (Number.isFinite(c) && c >= 0)) &&
        !roads.has(key),
      "Invalid or duplicate physical road",
    );
    roads.set(key, { ...r, key, breaks: new Set([0, 1]), excluded: [], arcs: [] });
  }
  const resolve = (ref, index) => {
    const road = roads.get(identity(ref));
    check(
      road &&
        fraction(ref.start) &&
        (ref.end === undefined || (fraction(ref.end) && ref.start !== ref.end)),
      "Unresolved reference " + index + " on " + ref.source,
    );
    road.breaks.add(ref.start);
    if (ref.end !== undefined) road.breaks.add(ref.end);
    return road;
  };
  for (const ref of exclude) {
    check(fraction(ref.end), "Exclusion needs an interval");
    resolve(ref, "exclusion").excluded.push(ref);
  }
  const required = stops.map((s, i) => resolve(s, i));
  for (const road of roads.values()) {
    const breaks = [...road.breaks].sort((a, b) => a - b);
    for (let i = 1; i < breaks.length; i++) {
      const a = breaks[i - 1],
        b = breaks[i];
      if (road.excluded.some((e) => a < Math.max(e.start, e.end) && b > Math.min(e.start, e.end))) continue;
      for (const [start, end, cost] of [
        [a, b, road.forward],
        [b, a, road.backward],
      ]) {
        if (cost == null) continue;
        const from = node(road, start),
          to = node(road, end);
        const arc = {
          from,
          to,
          key: road.key,
          start,
          end,
          lengthM: road.lengthM * (b - a),
          cost: cost * (b - a),
        };
        road.arcs.push(arc);
        if (!graph.has(from)) graph.set(from, []);
        graph.get(from).push(arc);
      }
    }
  }
  const tasks = [];
  for (const [i, s] of stops.entries()) {
    const road = required[i];
    tasks.push({ at: node(road, s.start), stop: i });
    if (s.end === undefined) continue;
    const sign = Math.sign(s.end - s.start);
    const arcs = road.arcs.filter(
      (a) =>
        Math.sign(a.end - a.start) === sign &&
        between(a.start, s.start, s.end) &&
        between(a.end, s.start, s.end),
    );
    if (sign < 0) arcs.reverse();
    let current = s.start;
    for (const arc of arcs) {
      if (arc.start !== current) break;
      tasks.push({ at: arc.to, lock: arc, stop: i });
      current = arc.end;
    }
    if (current !== s.end) return { routes: [], reason: "lock", stop: i, source: s.source, expanded: 0 };
  }
  // Uniform-cost search over simple connectors. Reset visited nodes at
  // each stop, so a deliberate return or repeated lock is still legal.
  const pending = [],
    routes = [];
  let entries = 0,
    queued = 0,
    expanded = 0,
    furthest = 0,
    limited = false;
  function push(state) {
    if (++queued > maxStates || (entries += state.arcs.length) > 2000000)
      throw RangeError("Itinerary search budget exceeded");
    let i = pending.length;
    while (i > 0) {
      const p = (i - 1) >> 1;
      if (compare(pending[p], state) <= 0) break;
      pending[i] = pending[p];
      i = p;
    }
    pending[i] = state;
  }
  function pop() {
    const root = pending[0],
      tail = pending.pop();
    if (pending.length) {
      let i = 0;
      while (2 * i + 1 < pending.length) {
        let j = 2 * i + 1;
        if (j + 1 < pending.length && compare(pending[j + 1], pending[j]) < 0) j++;
        if (compare(tail, pending[j]) <= 0) break;
        pending[i] = pending[j];
        i = j;
      }
      pending[i] = tail;
    }
    return root;
  }
  push({
    at: tasks[0].at,
    next: 1,
    visited: new Set([tasks[0].at]),
    arcs: [],
    cost: 0,
    lengthM: 0,
    lockedM: 0,
    signature: "",
  });
  while (pending.length && routes.length < count) {
    signal?.throwIfAborted();
    const s = pop();
    expanded++;
    let next = s.next,
      visited = s.visited;
    while (tasks[next] && !tasks[next].lock && tasks[next].at === s.at) {
      next++;
      visited = new Set([s.at]);
    }
    if (!tasks[next]) {
      if (s.lengthM < minM) {
        limited = true;
        continue;
      }
      routes.push({ arcs: s.arcs, cost: s.cost, lengthM: s.lengthM, lockedM: s.lockedM });
      continue;
    }
    const { stop, lock } = tasks[next];
    furthest = Math.max(stop, furthest);
    for (const arc of lock ? [lock] : (graph.get(s.at) ?? [])) {
      if (!lock && visited.has(arc.to)) continue;
      const lengthM = s.lengthM + arc.lengthM;
      if (lengthM > maxM) {
        limited = true;
        continue;
      }
      check(s.arcs.length < 4096, "Itinerary path limit");
      push({
        at: arc.to,
        next: lock ? next + 1 : next,
        visited: lock ? new Set([arc.to]) : new Set(visited).add(arc.to),
        arcs: [...s.arcs, { ...arc, locked: !!lock }],
        cost: s.cost + arc.cost,
        lengthM,
        lockedM: s.lockedM + (lock ? arc.lengthM : 0),
        signature: s.signature + JSON.stringify([arc.key, arc.start, arc.end]),
      });
    }
  }
  return routes.length
    ? { routes, expanded }
    : {
        routes,
        expanded,
        reason: limited ? "length" : "disconnected",
        stop: furthest,
        source: stops[furthest].source,
      };
}
