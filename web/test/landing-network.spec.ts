import { expect, test } from "@playwright/test";
import type { Ring } from "../src/landing/model";
import { network } from "../src/landing/network";

const a: Ring[number] = [0, 0];
const b: Ring[number] = [0.001, 0];
const bend: Ring[number] = [0.001, 0.001];
const area: Ring = [
  [-0.002, -0.002],
  [0.002, -0.002],
  [0.002, 0.002],
  [-0.002, 0.002],
];

function road(lines: Ring[], restrictions: unknown[] = [], closed = false) {
  const refs = [
    { connector_id: "a", at: 0 },
    { connector_id: "b", at: closed ? 0.25 : 1 },
  ];
  if (closed) refs.push({ connector_id: "a", at: 1 });
  const connectors: GeoJSON.Feature[] = [a, b].map((coordinates, i) => ({
    type: "Feature",
    geometry: { type: "Point", coordinates },
    properties: { "@layer": "connector", id: refs[i].connector_id },
  }));
  const fragments: GeoJSON.Feature[] = lines.map((coordinates) => ({
    type: "Feature",
    geometry: { type: "LineString", coordinates },
    properties: {
      "@layer": "segment",
      id: "road",
      subtype: "road",
      class: "residential",
      connectors: JSON.stringify(refs),
      access_restrictions: JSON.stringify(restrictions),
    },
  }));
  return network([...connectors, ...fragments], area).segments;
}

test("a closed road keeps the bends, length and bounds of its return leg", () => {
  const segments = road([[a, b, bend, [0, 0.001], a]], [], true);
  expect(segments.map((s) => s.geom)).toEqual([
    "LINESTRING(0 0,0.001 0)",
    "LINESTRING(0.001 0,0 0)",
    "LINESTRING(0.001 0,0.001 0.001,0 0.001,0 0)",
    "LINESTRING(0 0,0 0.001,0.001 0.001,0.001 0)",
  ]);
  expect(segments[2].lengthM).toBeCloseTo(3 * segments[0].lengthM, 3);
  expect(segments[2].bbox).toEqual([0, 0, 0.001, 0.001]);
});

test("use the fragment covering both ends, or the chord when split between tiles", () => {
  const clipped: Ring[] = [
    [a, [0.0003, 0]],
    [[0.0007, 0], b],
  ];
  expect(road(clipped)[0].geom).toBe("LINESTRING(0 0,0.001 0)");
  expect(road([...clipped, [a, bend, b]])[0].geom).toBe("LINESTRING(0 0,0.001 0.001,0.001 0)");
});

test("a null condition makes a denial unconditional", () => {
  expect(road([[a, b]], [{ access_type: "denied", when: null }])).toEqual([]);
});

test("a null range applies a directional restriction to the entire street", () => {
  const segments = road([[a, b]], [
    null,
    { access_type: "denied", between: null, when: { heading: "backward" } },
  ]);
  expect(segments).toMatchObject([
    { from: "j-a", to: "j-b", car: true, bike: true, foot: true },
    { from: "j-b", to: "j-a", car: false, bike: false, foot: true },
  ]);
});
