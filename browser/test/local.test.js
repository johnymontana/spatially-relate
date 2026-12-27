import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { openSpatial } from "../index.js";
import { openLocal, exclusionIndex, fromWkt, toWkt } from "../local.js";
const assets = { localWasm: readFileSync(new URL("../generated/relate_geo_local_bg.wasm", import.meta.url)) };
const shape = (id, geom, priority = 1) => ({ frame: "yard", id, geom, priority });
const parent = shape("lodge", "POLYGON((0 0,20 0,20 20,0 20,0 0),(8 8,8 12,12 12,12 8,8 8))");
const parts = [
  shape("a", "POLYGON((-2 0,10 0,10 20,-2 20,-2 0))"),
  shape("b", "POLYGON((6 0,14 0,14 20,6 20,6 0))"),
  shape("orphan", "POLYGON((20 0,22 0,22 5,20 5,20 0))"),
];
test("local XY conversions preserve nesting and reject malformed or unsupported shapes", () => {
  for (const wkt of [
    "POINT(0.00001 -2)",
    "LINESTRING(1 0,2 0)",
    "MULTILINESTRING((1 0,2 0),(3 0,2 0))",
    parent.geom,
    "MULTIPOLYGON(((0 0,4 0,4 4,0 4,0 0)),((8 0,10 0,10 2,8 2,8 0)))",
  ]) assert.equal(toWkt(fromWkt(wkt)), wkt);
  assert.deepEqual(fromWkt(" point ( .5 -2E-7 ) "), { type: "Point", coordinates: [0.5, -2e-7] });
  for (const invalid of [
    "MULTIPOINT((0 1))", "POINT EMPTY", "POINT(1 2 3)", "POINT(0 0)junk", "POINT(1e500 2)",
    "LINESTRING(0 1)", "POLYGON((0 0,1 1,1 2,0 1))", "MULTIPOLYGON((0 0,1 1,1 2,0 0))",
  ]) assert.throws(() => fromWkt(invalid));
  assert.throws(() => toWkt({ type: "Point", coordinates: [0, NaN] }));
  assert.throws(() => toWkt({ type: "MultiPoint", coordinates: [[0, 1]] }));
  assert.throws(() => toWkt({ type: "Polygon", coordinates: [[[0, 0], [1, 1], [1, 2], [0, 1]]] }));
});

test("one strip leaves two pieces with one courtyard, with the same visits as WKT", async () => {
  const geo = await openLocal(assets);
  const ring = (x, y, w, h) => [[x, y], [x + w, y], [x + w, y + h], [x, y + h], [x, y]];
  const courtyard = ring(3, 2, 4, 4).reverse();
  const parent = { id: "lodge", geometry: { type: "Polygon", coordinates: [ring(0, 0, 20, 20), courtyard] } };
  const parts = [{ id: "strip", priority: 1, geometry: { type: "Polygon", coordinates: [ring(0, 8, 20, 4)] } }];
  const frame = "yard";
  const options = { frame, parent, parts };
  const baseline = geo.partition(options);
  const result = geo.partition({ ...options, includeGeometry: true });
  assert.deepEqual(result.faces.map(({ geometry, ...row }) => row), baseline.faces);
  assert.deepEqual(result.faces.map((f) => [f.owner, f.areaM2]), [["lodge", 304], ["strip", 80]]);
  const pieces = result.faces[0].geometry.coordinates;
  assert.equal(pieces.length, 2);
  assert.equal(pieces.filter((rings) => rings.length === 1).length, 1);
  const hole = pieces.find((rings) => rings.length === 2)[1];
  assert.deepEqual(new Set(hole.map(String)), new Set(courtyard.map(String)));
  for (const face of result.faces) {
    assert.equal(face.geometry.type, "MultiPolygon");
    assert.equal(toWkt(face.geometry), face.geom);
  }
  const maxBytes = Buffer.byteLength(JSON.stringify(result)) - 1;
  assert.deepEqual(geo.partition({ ...options, maxBytes }), baseline);
  assert.throws(() => geo.partition({ ...options, maxBytes, includeGeometry: true }), /byte limit/);
  assert.throws(() => geo.partition({ ...options, maxVertices: 4 }), /limit/);
  assert.throws(() => geo.partition({ ...options, parts: [{ ...parts[0], priority: undefined }] }), /priority/);
  const route = { id: "road", geometry: { type: "LineString", coordinates: [[-5, -2], [25, -2], [-5, -2]] } };
  const visits = geo.proximity({ frame, route, targets: [parent], radiusM: 2 });
  assert.equal(visits.length, 2);
  assert.deepEqual(visits, geo.proximity({
    route: shape("road", "LINESTRING(-5 -2,25 -2,-5 -2)"),
    targets: [shape("lodge", "POLYGON((0 0,20 0,20 20,0 20,0 0),(3 2,3 6,7 6,7 2,3 2))")],
    radiusM: 2,
  }));
});

test("local shapes require an unambiguous frame and geometry", async () => {
  const geo = await openLocal(assets);
  const geometry = fromWkt(parent.geom);
  const item = { id: parent.id, geometry };
  const frame = "yard";
  const partition = (parent, options) => geo.partition({ frame, parent, parts: [], ...options });
  for (const invalid of [undefined, "", "WGS84"]) assert.throws(() => partition(item, { frame: invalid }), /frame/);
  assert.throws(() => partition({ ...item, geom: parent.geom }), /geom/);
  assert.throws(() => partition({ ...item, frame: "other" }), /frame/);
  assert.throws(() => partition(item, { signal: AbortSignal.abort() }), { name: "AbortError" });
  const collection = { type: "FeatureCollection", features: [{ ...item, type: "Feature" }] };
  for (const bad of [{ frame: "other" }, { crs: { type: "name" } }]) {
    const nested = { ...item, geometry: { ...geometry, ...bad } };
    assert.throws(() => partition(nested), /frame/);
    for (const left of [
      { ...collection, ...bad },
      { ...collection, features: [{ ...collection.features[0], ...bad }] },
      { ...collection, features: [{ ...nested, type: "Feature" }] },
    ]) assert.throws(() => geo.join({ frame, left, right: collection, radiusM: 1 }), /frame/);
  }
});

test("disjoint partition preserves a courtyard, outside area, ties and orphans", async () => {
  const geo = await openLocal(assets);
  const result = geo.partition({ parent, parts });
  assert.equal(result.areaM2, 384);
  assert.equal(result.overlapM2, 72);
  assert.equal(result.unclaimedM2, 120);
  assert.equal(
    result.faces.reduce((n, f) => n + f.areaM2, 0),
    384,
  );
  assert.ok(result.faces.some((f) => f.owner === "a" && f.ambiguous && f.competing[0] === "b"));
  assert.equal(result.parts[0].outsideM2, 48);
  assert.ok(result.parts.at(-1).orphan);
  assert.deepEqual(result, geo.partition({ parent, parts: parts.toReversed() }));
  assert.throws(() => geo.partition({ parent, parts, maxVertices: 4 }), /limit/);
  assert.throws(() => geo.partition({ parent, parts, maxBytes: 10 }), /limit/);
  assert.throws(() => geo.partition({ parent, parts: [{ ...parts[0], priority: undefined }] }), /priority/);
  assert.throws(() => geo.partition({ parent, parts: [{ ...parts[0], frame: "other" }] }), /frame/);
  assert.throws(() => geo.partition({ parent, parts: [shape("bad", "POLYGON((0 0,2 2,2 0,0 2,0 0))")] }));
  assert.throws(() => geo.partition({ parent, parts, signal: AbortSignal.abort() }), { name: "AbortError" });
});
test("ordered wall encounters, isolated tangency and courtyard gaps", async () => {
  const geo = await openLocal(assets);
  const near = (line, radiusM = 2, targets = [parent]) =>
    geo.proximity({ route: shape("road", "LINESTRING(" + line + ")"), radiusM, targets, toleranceM: 1e-7 });
  const passes = near("-5 -2,25 -2,-5 -2");
  assert.deepEqual(
    passes.map((r) => [Math.round(r.startM), Math.round(r.endM), r.distanceM]),
    [
      [5, 25, 2],
      [35, 55, 2],
    ],
  );
  const split = near("-5 -2,4 -2,10 -2,25 -2");
  assert.ok(Math.abs(split[0].startM - passes[0].startM) < 1e-6);
  assert.ok(Math.abs(split[0].endM - passes[0].endM) < 1e-6);
  const [wall] = near("5 -1,15 -1", 1.5);
  assert.equal(wall.distanceM, 1);
  assert.deepEqual(wall.targetPoint, [5, 0]);
  assert.deepEqual(near("5 -3,15 -3"), []);
  const hole = near("0 10,20 10", 0);
  assert.equal(hole.length, 2);
  assert.equal(hole[0].endM, 8);
  assert.equal(hole[1].startM, 12);
  const [touch] = near("-1 0,1 0", 1, [shape("p", "POINT(0 1)")]);
  assert.ok(touch.endM - touch.startM < 1e-6);
  const [rev] = near("15 -1,5 -1", 1.5);
  assert.deepEqual(rev.targetPoint, wall.targetPoint);
});
test("tiled discs, narrow crossings, asymmetric line reversal and height conflicts", () => {
  const frame = "yard",
    wall = {
      frame,
      kind: "building",
      id: "roof",
      source: "survey",
      priority: 2,
      geometry: {
        type: "Polygon",
        coordinates: [
          [
            [0, 0],
            [20, 0],
            [20, 20],
            [0, 20],
            [0, 0],
          ],
          [
            [8, 8],
            [8, 12],
            [12, 12],
            [12, 8],
            [8, 8],
          ],
        ],
      },
    };
  const road = {
    ...wall,
    kind: "road",
    id: "deck",
    level: 1,
    height: [4, 5],
    geometry: {
      type: "LineString",
      coordinates: [
        [-5, 0],
        [-5, 20],
      ],
    },
    leftM: 0.1,
    rightM: 0.2,
  };
  const batch = [
    { start: [10, 10], radiusM: 1 },
    { start: [10, 10], radiusM: 2 },
    { start: [-6, 5], end: [-4, 5] },
    { start: [-5, 5], level: 0 },
    { start: [-5, 5], level: 0, height: [4, 4] },
    { start: [-4.85, 5] },
  ].map((q) => ({ frame, ...q }));
  const index = exclusionIndex([wall, road], { frame, tileSizeM: 2 });
  const report = index.query(batch, { debug: true });
  assert.deepEqual([...report.blocked], [0, 1, 1, 0, 1, 1]);
  assert.equal(report.results[4].blocker.reason, "conflict");
  assert.equal(report.results[2].blocker.reason, "unknown");
  const reverse = exclusionIndex(
    [
      {
        ...road,
        geometry: { ...road.geometry, coordinates: road.geometry.coordinates.toReversed() },
        leftM: 0.2,
        rightM: 0.1,
      },
      wall,
    ],
    { frame, tileSizeM: 5 },
  );
  assert.deepEqual(
    batch.map((q) => reverse.query([q]).results[0].blocker),
    report.results.map((q) => q.blocker),
  );
  assert.throws(() => exclusionIndex([wall], { frame, maxBytes: 100 }));
  assert.throws(() => index.query(batch, { signal: AbortSignal.abort() }), { name: "AbortError" });
});
test("direct geographic pairs agree with the full geometry join", async (t) => {
  const geo = await openLocal(assets);
  function feature(id, type, coordinates) {
    return { type: "Feature", id, properties: { id }, geometry: { type, coordinates } };
  }
  const ring = (a, b) => [
    [a, a],
    [b, a],
    [b, b],
    [a, b],
    [a, a],
  ];
  const left = {
    type: "FeatureCollection",
    features: [
      feature("road", "LineString", [
        [0.0004, 0.0005],
        [0.0006, 0.0005],
      ]),
    ],
  };
  const right = {
    type: "FeatureCollection",
    features: [
      feature("hotel", "Polygon", [ring(0, 0.001), ring(0.0003, 0.0007).reverse()]),
      feature("wall", "LineString", [
        [0, 0.0006],
        [0.001, 0.0006],
      ]),
    ],
  };
  const s = await openSpatial({
    ontology: false,
    relateWasm: readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
    spatialWasm: readFileSync(new URL("../generated/relate_geo_web_bg.wasm", import.meta.url)),
  });
  t.after(() => s.close());
  for (const [label, body] of [
    ["Section", left],
    ["Building", right],
  ])
    await s.run("geo-import", { label, key: "id" }, new File([JSON.stringify(body)], "example.geojson"));
  await s.run("geo-enrich", {
    from: "Section",
    to: "Building",
    predicate: "dwithin",
    geometry: true,
    "distance-m": 50,
    props: ["distanceM"],
  });
  const { rows } = await s.query(
    "MATCH (a:Section)-[r:NEAR]->(b:Building) RETURN a.key AS a,b.key AS b,r.distanceM AS d ORDER BY b.key",
  );
  const pairs = geo.join({ left, right, radiusM: 50 });
  assert.equal(pairs.length, 2);
  assert.equal(rows.length, 2);
  for (const [i, p] of pairs.entries()) {
    assert.deepEqual([p.from, p.to], [rows[i].a, rows[i].b]);
    assert.ok(Math.abs(rows[i].d - p.distanceM) < 1e-5);
  }
  assert.throws(() => geo.join({ left, right, radiusM: 1, maxCandidates: 1 }), /limit/);
});

test("disconnected faces, winding, and zero-distance interior ties", async () => {
  const geo = await openLocal(assets);
  const parent = shape("lot", "MULTIPOLYGON(((0 0,4 0,4 4,0 4,0 0)),((8 0,10 0,10 2,8 2,8 0)))");
  const result = geo.partition({ parent, parts: [shape("a", "POLYGON((2 0,2 4,8 4,8 0,2 0))")] });
  const reversed = geo.partition({ parent, parts: [shape("a", "POLYGON((2 0,8 0,8 4,2 4,2 0))")] });
  assert.deepEqual(result, reversed);
  assert.deepEqual([result.areaM2, result.unclaimedM2, result.parts[0].outsideM2], [20, 12, 16]);
  const inside = (geom) => geo.proximity({ route: shape("r", geom), targets: [parent], radiusM: 0 })[0];
  assert.deepEqual(inside("LINESTRING(3 1,1 1)").routePoint, inside("LINESTRING(1 1,3 1)").routePoint);
  assert.throws(
    () =>
      geo.proximity({
        route: shape("r", "LINESTRING(0 1,10 1)"),
        targets: [parent],
        radiusM: 0,
        maxBytes: 40,
      }),
    /limit/,
  );
});

test("tile queries across an 8 km road retain bounded debug output", () => {
  const frame = "track";
  const road = {
    frame,
    id: "road",
    source: "survey",
    kind: "road",
    priority: 1,
    leftM: 3,
    rightM: 2,
    geometry: {
      type: "LineString",
      coordinates: [
        [0, 0],
        [8000, 0],
      ],
    },
  };
  const index = exclusionIndex([road], { frame, maxBytes: 1000000 });
  const batch = Array.from({ length: 2000 }, (_, i) => ({ frame, start: [4 * i, 4], radiusM: 1 }));
  const { blocked, tests, peakBytes } = index.query(batch);
  assert.equal(index.cells, 322);
  assert.equal(tests, 10000);
  assert.ok(peakBytes < 1000000);
  assert.ok(blocked.every((x) => x === 1));
  assert.throws(
    () =>
      index.query(
        batch.map((q) => ({ ...q, end: [8000, 4] })),
        { debug: true },
      ),
    /budget/,
  );
});
