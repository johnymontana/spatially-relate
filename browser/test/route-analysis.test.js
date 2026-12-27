import test from "node:test";
import assert from "node:assert/strict";
import {
  measureAxis,
  projectionVisits,
  resolveObservations,
  diverseRoutes,
  analyzeProfile,
  correspondLines,
  transferCrossing,
  planEdits,
} from "../analysis.js";
import { readFileSync } from "node:fs";
import { openSpatial } from "../index.js";

test("edge measures round trip at repeated coordinates and reverse", () => {
  const axis = measureAxis([0, 30, 30, 60], [0, 50, 50, 80]);
  const { start, end } = axis.interval({ startM: 15, endM: 45 });
  assert.deepEqual([start.drivenM, end.drivenM], [25, 65]);
  assert.equal(axis.forward(30).edge, 2);
  assert.deepEqual(axis.stations([0, 25, 50, 65, 80]), [0, 15, 30, 45, 60]);
  assert.deepEqual(
    [15, 45].map((x) => measureAxis([0, 30, 60], [0, 30, 80]).forward(x).drivenM),
    [15, 55],
  );
  for (const values of [[0], [0, NaN], [0, -1], [0, 0]]) assert.throws(() => measureAxis([0, 1], values));
});
test("local minima discard artificial clamps but retain returns and level hints", async (t) => {
  const s = await openSpatial({
    ontology: false,
    relateWasm: readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
    spatialWasm: readFileSync(new URL("../generated/relate_geo_web_bg.wasm", import.meta.url)),
  });
  t.after(() => s.close());
  const at = [40, 20];
  const pick = (xs, levels, level) => {
    const line = {
      geometry: { type: "LineString", coordinates: xs.map((x) => [x, 0]) },
      frame: "local",
      levels,
    };
    return projectionVisits(line, at, s.project(line, [{ at, level }], 100)[0].candidates, {
      preferredM: 195,
    });
  };
  for (const xs of [[0, 60, 120], Array.from({ length: 121 }, (_, i) => i)])
    assert.deepEqual(
      pick(xs).visits.map((v) => v.distanceM),
      [40],
    );
  const both = pick([0, 120, 0]);
  assert.deepEqual(
    both.visits.map((v) => v.offsetM),
    [20, -20],
  );
  assert.equal(both.active.distanceM, 200);
  assert.equal(pick([0, 120, 0], [1, 2], 1).visits.length, 1);
});
test("picking uses local residual minima before station preference on a sampled bend", async (t) => {
  const s = await openSpatial({
    ontology: false,
    relateWasm: readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
    spatialWasm: readFileSync(new URL("../generated/relate_geo_web_bg.wasm", import.meta.url)),
  });
  t.after(() => s.close());
  const at = [0, 1];
  for (const length of [64, 256]) {
    const coordinates = Array.from({ length }, (_, i) => {
      const angle = i * Math.PI / (length - 1);
      return [20 * Math.cos(angle), 20 * Math.sin(angle)];
    });
    const line = { frame: "local", geometry: { type: "LineString", coordinates } };
    const [{ candidates }] = s.project(line, [{ at }], 25);
    const raw = structuredClone(candidates);
    const all = projectionVisits(line, at, candidates);
    if (length === 64) assert.equal(all.visits.length, 21);
    const { visits, active } = projectionVisits(line, at, candidates, { mode: "pick", preferredM: 0 });
    assert.deepEqual(visits, [all.active]);
    assert.equal(active.edge, length / 2 - 1);
    assert.ok(Math.abs(active.distanceM - 10 * Math.PI) < 0.01);
    assert.deepEqual(candidates, raw);
  }
  const pick = (coordinates, levels, type = "LineString") => {
    const line = { frame: "local", geometry: { type, coordinates }, levels };
    const [{ candidates }] = s.project(line, [{ at }], 2);
    return projectionVisits(line, at, candidates, { mode: "pick", preferredM: 100 });
  };
  const fold = pick([[-5, 0], [5, 0], [-5, 0]]);
  assert.deepEqual(fold.visits.map(v => v.distanceM), [5, 15]);
  assert.equal(fold.active.distanceM, 15);
  const crossing = pick([[-5, -4], [5, 6], [-5, 6], [5, -4]]);
  assert.deepEqual(crossing.visits.map(v => v.edge), [0, 2]);
  const bend = [[-1, -4], [0, 0], [1, -4]];
  const decks = pick([[-4, 0], [0, -1], [4, 0]], [1, 2]);
  assert.deepEqual(decks.visits.map(v => v.level), [1, 2]);
  const split = pick([bend, bend], undefined, "MultiLineString");
  assert.deepEqual(split.visits.map(v => v.component), [0, 1]);
  assert.throws(() => projectionVisits({}, at, [], { mode: "invalid" }), /mode/);
});
test("picking keeps separate local minima and breaks plateau ties by station across north", () => {
  const line = { frame: "local", geometry: {
    type: "LineString", coordinates: [[0,0], [-1,5], [0,10], [1,15], [0,20], [1,25]],
  } };
  const candidates = [1, 1, 3, 3, 2].map((residualM, edge) => ({
    component: 0, edge, edgeFraction: 0.5, distanceM: edge * 5 + 2.5, level: null,
    headingDeg: [349, 11, 11, 349, 11][edge], residualM,
  }));
  const { visits, active } = projectionVisits(line, [0, 10], candidates.toReversed(), {
    mode: "pick", preferredM: 23,
  });
  assert.deepEqual(visits, [candidates[0], candidates[4]]);
  assert.equal(active, candidates[4]);
});
test("partition observations, retain unsupported values and expose conflicts", () => {
  const visits = [
    { id: "a", lengthM: 20 },
    { id: "b", lengthM: 20 },
  ];
  const row = (id, value, priority, startM, endM) => ({
    id,
    visit: "a",
    field: "surface",
    value,
    priority,
    startM,
    endM,
  });
  const rows = [
    row("osm", "dirt", 1, 0, 18),
    row("road", 0, 2, 1, 10),
    row("survey", false, 3, 3, 4),
    row("patch", true, 3, 3, 3.25),
    row("unknown", "?", 1, 18, 19),
  ];
  const run = (obs) =>
    resolveObservations(visits, obs, { map: (o) => (o.value === "?" ? undefined : o.value) });
  const [a, b] = run(rows);
  assert.deepEqual(run([...rows].reverse()), [a, b]);
  assert.equal(a.coveredM, 17.75);
  assert.equal(b.gapM, 20);
  assert.deepEqual(
    a.pieces.map((p) => p.state),
    ["selected", "selected", "conflict", "negative", "selected", "selected", "unsupported", "missing"],
  );
  assert.equal(a.pieces[1].value, 0);
  assert.equal(a.pieces.at(-2).observations[0].value, "?");
  assert.throws(() => run([{ ...rows[0], dependencies: ["osm"] }]), /osm -> osm/);
  assert.throws(
    () =>
      run([
        { ...rows[0], units: "m" },
        { ...rows[1], units: "ft" },
      ]),
    /units/,
  );
});
test("interval union separates locks, short spurs and levels from scores", () => {
  const span = (start, end, key = "a", level = 1) => ({ key, level, start, end, lengthM: 100 });
  const a = { id: "A", score: 4, spans: [span(0, 0.75), span(0.75, 0)] },
    b = { id: "B", score: 4, spans: [span(1, 0.25)] };
  const c = { id: "C", score: 2, spans: [span(0, 1, "a", 2)] },
    d = { id: "D", score: 3, spans: [...a.spans, span(0, 0.04, "spur")] };
  const r = diverseRoutes([b, a, d, c], { minUniqueM: 10 });
  assert.deepEqual(r.selected, ["A", "B", "C"]);
  assert.equal(r.matrix[0][1].sharedM, 50);
  assert.equal(r.matrix[0][3].sharedM, 0);
  assert.equal(r.routes[0].metres, 75);
  const lock = { ...span(0, 1), locked: true };
  assert.equal(
    diverseRoutes([
      { ...a, spans: [lock] },
      { ...b, spans: [{ ...lock, start: 1, end: 0 }] },
    ]).matrix[0][1].lockedM,
    100,
  );
});
test("grades never cross a void, signs mirror and adjacent links share an apex", () => {
  const points = [
    [0, 0],
    [10, 0],
    [20, 0],
    [20, 10],
    [20, 20],
  ];
  const rows = points.map(([x, y], i) => ({ m: i * 10, x, y, z: [0, 1, 1, 2, 3][i] }));
  const options = {
    grade: 0.05,
    bridgeM: 10,
    visits: [
      { id: "a", startM: 0, endM: 20 },
      { id: "b", startM: 20, endM: 40 },
    ],
  };
  const a = analyzeProfile(rows, options);
  assert.equal(a.runs[0].bridgedM, 10);
  assert.deepEqual(a.turns[0].visits, ["a", "b"]);
  const reverse = analyzeProfile(
    rows.toReversed().map((v, i) => ({ ...v, m: i * 10 })),
    options,
  );
  assert.ok(Math.abs(reverse.turns[0].degrees + a.turns[0].degrees) < 1e-9);
  assert.equal(reverse.runs[0].direction, -1);
  const gap = analyzeProfile(rows.with(2, { ...rows[2], valid: false, z: NaN }), options);
  assert.equal(gap.unknownM, 20);
  assert.equal(gap.runs.length, 2);
  assert.equal(analyzeProfile(rows.with(3, { ...rows[3], part: "new" }), options).knownM, 20);
});
const src = {
  id: "survey",
  frame: "local",
  version: "v1",
  level: 1,
  xy: [
    [10, 0],
    [30, 0],
  ],
};
test("correspondences keep target fractions, exclusions and competing hairpin legs", () => {
  const dst = {
    ...src,
    id: "road",
    xy: [
      [0, 0],
      [100, 0],
    ],
  };
  const match = (targets) => correspondLines(src, targets, { radiusM: 2, stepM: 1 });
  assert.deepEqual(match([dst]).runs[0].fractions, [0.1, 0.3]);
  assert.deepEqual(match([{ ...dst, xy: dst.xy.toReversed() }]).runs[0].fractions, [0.9, 0.7]);
  assert.deepEqual(match([{ ...dst, level: 0 }]).excluded, ["road"]);
  const hairpin = {
    ...dst,
    id: "fold",
    xy: [
      [0, 0],
      [40, 0],
      [40, 0.3],
      [0, 0.3],
    ],
  };
  assert.ok(match([hairpin]).runs[0].ambiguous);
  assert.deepEqual(match([dst, hairpin]), match([hairpin, dst]));
});
test("misses have signed overshoot but no point even inside uncertainty", () => {
  const hit = { frame: "local", source: "survey", visit: "one", atM: 30 };
  const span = { ...hit, target: "road", targetVisit: "two", from: [0, 27], to: [0, 27], lateralM: 0.5 };
  const run = (spans, atM = 30) => transferCrossing({ ...hit, atM }, spans, { uncertaintyM: 1, nearM: 2 });
  assert.equal(run([span]).state, "nearEnd");
  assert.equal(run([span]).candidates[0].interval, null);
  assert.equal(run([{ ...span, to: [27, 0] }]).candidates[0].overshootM, -3);
  assert.deepEqual(run([span], 26.5).candidates[0].interval, [25.5, 27]);
  assert.equal(run([span, span], 12).state, "ambiguous");
  assert.equal(transferCrossing(hit, [span]).state, "unknown");
  assert.equal(run([span], 33.33 - 0.39).state, "outside");
});
test("edit review rejects drift, branch order, ambiguity and lock changes", () => {
  const v = {
    id: "v",
    source: "road",
    fractions: [0, 1],
    xy: [
      [0, 0],
      [100, 0],
    ],
    attributes: { surface: "sealed" },
  };
  const old = { visits: [v], frame: "yard", units: "m", version: "1" };
  const edit = {
    id: "e",
    visit: "v",
    source: "road",
    fractions: [0.3, 0.7],
    scope: "visit",
    locks: ["surface"],
  };
  const run = (visits, matches, patch) =>
    planEdits(old, { ...old, version: "2", visits }, [{ ...edit, ...patch }], { maxDriftM: 1, matches })[0];
  assert.equal(run([{ ...v, fractions: [1, 0], xy: v.xy.toReversed() }]).pieces[0].direction, -1);
  const extra = {
    ...v,
    id: "later",
    fractions: [0.5, 1],
    xy: [
      [50, 0],
      [100, 0],
    ],
  };
  assert.ok(run([v, extra]).conflicts.includes("ambiguous"));
  assert.ok(run([v, extra], [], { scope: "physical" }).accepted);
  assert.ok(
    run([
      {
        ...v,
        xy: [
          [0, 2],
          [100, 2],
        ],
      },
    ]).conflicts.includes("drift"),
  );
  assert.ok(run([{ ...v, attributes: {} }]).conflicts.includes("locked:surface"));
  const split = ["a", "b"].map((id, i) => ({
    ...v,
    id,
    source: id,
    xy: [
      [50 * i, 0],
      [50 * i + 50, 0],
    ],
  }));
  const maps = split.map(({ id }, i) => ({
    source: "road",
    target: id,
    accepted: true,
    from: [i / 2, (i + 1) / 2],
    to: [0, 1],
  }));
  assert.ok(run(split, maps).accepted);
  assert.ok(run(split.toReversed(), maps).conflicts.includes("order"));
  assert.ok(run(split).conflicts.includes("gap"));
  assert.ok(run(split.slice(1), maps).conflicts.includes("gap"));
});
test("edit drift includes either revision's bends once, within the shared budget", () => {
  const edit = { id: "e", visit: "v", source: "r", scope: "visit", fractions: [0, 1] };
  const revision = (version, y) => ({
    version, frame: "local", units: "m",
    visits: [{
      id: "v", source: "r", fractions: [0, 1],
      xy: y ? [[2, 0], [6, y], [10, 0]] : [[2, 0], [10, 0]],
    }],
  });
  const run = (a, b, options = {}, edits = [edit]) =>
    planEdits(revision("a", a), revision("b", b), edits, { maxDriftM: 2, ...options })[0];
  assert.deepEqual(run(3, -3).pieces[0].driftM, [0, 0]);
  const options = { includeVertices: true, maxSamples: 3 };
  for (const stepM of [10, 5]) {
    const result = run(3, -3, { ...options, stepM });
    assert.deepEqual(result.conflicts, ["drift"]);
    assert.deepEqual(result.pieces[0].driftM, [0, 6, 0]);
  }
  for (const [a, b] of [[0, 3], [3, 0]]) {
    const result = run(a, b, options);
    assert.equal(result.accepted, false);
    assert.deepEqual(result.pieces[0].driftM, [0, 3, 0]);
  }
  assert.throws(() => run(0, 3, { ...options, maxSamples: 2 }), /Sample limit/);
  assert.throws(() => run(0, 3, { ...options, maxSamples: 5 }, [edit, edit]), /Sample limit/);
});
test("edit drift maps calibrated vertices through a clipped, reversed correspondence", () => {
  const old = {
    version: "one", frame: "yard", units: "m",
    visits: [{
      id: "v", source: "a", fractions: [0, 1],
      xy: [[0, 0], [1, 0], [2, 0], [4, 0], [8, 0], [10, 0]],
      vertexFractions: [0, 0.125, 0.25, 0.5, 0.75, 1],
    }],
  };
  const target = {
    id: "w", source: "b", fractions: [0, 1],
    xy: [[8, 0], [5, 4], [2, 0]], vertexFractions: [0, 0.25, 1],
  };
  const run = (v) => planEdits(
    old,
    { ...old, version: "two", visits: [v] },
    [{ id: "e", source: "a", visit: "v", scope: "visit", fractions: [0.25, 0.75] }],
    {
      includeVertices: true, maxSamples: 4, maxDriftM: 4,
      matches: [{ accepted: true, source: "a", target: "b", from: [0.25, 0.75], to: [1, 0] }],
    },
  )[0];
  for (const v of [target, {
    ...target, fractions: [1, 0], xy: target.xy.toReversed(), vertexFractions: [1, 0.25, 0],
  }]) {
    const result = run(v);
    const [piece] = result.pieces;
    assert.deepEqual(result.conflicts, ["drift"]);
    assert.deepEqual(piece.from, [2, 8]);
    assert.deepEqual(piece.to, v === target ? [10, 0] : [0, 10]);
    assert.deepEqual(piece.driftM.map((d) => d.toFixed(3)), ["0.000", "2.667", "4.123", "0.000"]);
  }
  for (const vertexFractions of [[0, 1], [0, NaN, 1], [0, 0, 1], [0, 2, 1], [1, 0.25, 0]])
    assert.throws(() => run({ ...target, vertexFractions }), /Invalid vertex fractions/);
});
test("edit drift counts a repeated midpoint once even with roundoff on a reversed span", () => {
  const visit = {
    id: "v", source: "r", fractions: [0.2, 0.8],
    xy: [[0, 0], [3, 0], [3, 0], [6, 0]],
    vertexFractions: [0.2, 0.5, 0.5, 0.8],
  };
  const old = { version: "a", frame: "local", units: "m", visits: [visit] };
  const reverse = {
    ...visit,
    fractions: visit.fractions.toReversed(),
    xy: visit.xy.toReversed(),
    vertexFractions: visit.vertexFractions.toReversed(),
  };
  const [plan] = planEdits(
    old,
    { ...old, version: "b", visits: [reverse] },
    [{ id: "e", source: "r", visit: "v", scope: "visit", fractions: visit.fractions }],
    { maxDriftM: 0, includeVertices: true, stepM: 3, maxSamples: 3 },
  );
  assert.deepEqual(plan.pieces[0].driftM, [0, 0, 0]);
});
import { directedItinerary, reverseItinerary } from "../analysis.js";
test("pinned anchors, locks and closures survive ties and reversal", () => {
  const ref = { source: "deck", level: 1, occurrence: 0 };
  const road = { ...ref, from: "a", to: "b", lengthM: 1000, forward: 10, backward: 11 };
  const snapshot = {
    version: "v1",
    roads: [
      road,
      { ...road, level: 0, from: "x", to: "y", forward: 1 },
      ...["main", "branch"].map((source) => ({ ...road, source, from: "b", to: "c" })),
    ],
  };
  const stops = [
    { ...ref, start: 0.25 },
    { ...ref, start: 0.75 },
  ];
  const run = (s, options = {}) => directedItinerary(snapshot, s, { version: "v1", ...options });
  assert.equal(run(stops).routes[0].lengthM, 500);
  const lock = { ...ref, start: 0.25, end: 0.75 };
  assert.equal(run([lock]).routes[0].lockedM, 500);
  assert.equal(run([lock], { exclude: [{ ...ref, start: 0.3, end: 0.4 }] }).reason, "lock");
  assert.equal(run([lock], { maxM: 450 }).reason, "length");
  assert.equal(
    run([
      { ...ref, start: 0 },
      { ...ref, start: 0.5, level: 0 },
    ]).reason,
    "disconnected",
  );
  const via = [lock, { ...ref, source: "main", start: 1 }];
  assert.deepEqual(reverseItinerary(reverseItinerary(via)), via);
  const result = run(via, { count: 2 });
  assert.deepEqual(
    result.routes.map((r) => r.lockedM),
    [500, 500],
  );
  assert.deepEqual(
    result,
    directedItinerary({ ...snapshot, roads: snapshot.roads.toReversed() }, via, {
      version: "v1",
      count: 2,
    }),
  );
  assert.equal(run([lock, lock]).routes[0].lockedM, 1000);
  assert.equal(run([lock], { exclude: [{ ...ref, level: 0, start: 0.3, end: 0.4 }] }).routes.length, 1);
  assert.throws(() => run(stops, { version: "v2" }), /version/);
  assert.throws(() => run(stops, { signal: AbortSignal.abort() }), { name: "AbortError" });
});
