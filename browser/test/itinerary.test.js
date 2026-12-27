import test from "node:test";
import assert from "node:assert/strict";
import { directedItinerary } from "../analysis.js";

const version = "v";
const road = (source, from, to, forward, lengthM = 100) => ({
  source, from, to, occurrence: 0, level: 0, lengthM, forward, backward: forward,
});
const run = (roads, stops, options) =>
  directedItinerary({ version, roads }, stops, { version, ...options });

test("one unbounded itinerary settles each junction once across parallel choices", () => {
  const roads = Array.from({ length: 15 }, (_, i) =>
    [1, 0].map((j) => road(i + "-" + j, String(i), String(i + 1), 100 + j)),
  ).flat();
  const stops = [{ ...roads[0], start: 0 }, { ...roads.at(-1), start: 1 }];
  const { expanded, routes: [route] } = run(roads, stops, { count: 1, maxStates: 16 });
  assert.equal(expanded, 16);
  assert.equal(route.cost, 1500);
  assert.equal(route.lengthM, 1500);
  assert.equal(route.arcs.length, 15);
  assert.throws(() => run(roads, stops, { maxStates: 15 }), /budget/);
  assert.throws(() => run(roads, stops, { count: 2, maxStates: 16 }), /budget/);
});

test("each leg starts fresh after anchors and directed locks", () => {
  const deck = road("deck", "a", "b", 3);
  const ramp = road("ramp", "b", "c", 2);
  const bypass = road("bypass", "b", "c", 4);
  const roads = [deck, ramp, bypass];
  const home = { ...deck, start: 0 };
  const stops = [
    home,
    { ...ramp, start: 1 },
    { ...deck, start: 1, end: 0.5 },
    home,
    { ...deck, start: 0, end: 1 },
  ];
  const exclude = [{ ...ramp, start: 0.4, end: 0.6 }];
  const { routes } = run(roads, stops, { exclude });
  assert.deepEqual(routes, run(roads, stops, { exclude, count: 2 }).routes.slice(0, 1));
  assert.equal(routes[0].cost, 17);
  assert.equal(routes[0].lockedM, 150);
  assert.deepEqual(
    routes[0].arcs.filter((a) => a.locked).map((a) => [a.start, a.end]),
    [[1, 0.5], [0, 0.5], [0.5, 1]],
  );
  const oneWay = roads.map((r) => ({ ...r, backward: null }));
  const failure = run(oneWay, stops);
  assert.equal(failure.reason, "lock");
  assert.equal(failure.stop, 2);
  const disconnected = run(oneWay, [home, stops[1], home]);
  assert.equal(disconnected.reason, "disconnected");
  assert.equal(disconnected.stop, 2);
  assert.equal(disconnected.source, "deck");
});

test("ties use length then signature, while length bounds can require a costlier path", () => {
  const roads = [
    road("direct", "a", "c", 2, 10),
    road("long", "a", "b", 0, 50),
    road("z", "a", "b", 0, 30),
    road("y", "a", "b", 0, 30),
    road("last", "b", "c", 1, 20),
  ];
  const stops = [{ ...roads[0], start: 0 }, { ...roads[0], start: 1 }];
  const result = run(roads, stops);
  assert.deepEqual(result, run(roads.toReversed(), stops));
  assert.deepEqual(result.routes[0], run(roads, stops, { count: 2 }).routes[0]);
  assert.equal(JSON.parse(result.routes[0].arcs[0].key)[0], "y");
  assert.equal(run(roads, stops, { maxM: 15 }).routes[0].cost, 2);
  assert.equal(run(roads, stops, { minM: 60 }).routes[0].lengthM, 70);
});
