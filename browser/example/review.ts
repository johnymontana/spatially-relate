// Run unchanged in a module worker or Node 24 after installing the archive.
import {
  measureAxis,
  resolveObservations,
  analyzeProfile,
  diverseRoutes,
  correspondLines,
  transferCrossing,
  planEdits,
  directedItinerary,
} from "@johnymontana/spatially-relate/analysis";

export function review() {
  const axis = measureAxis([0, 30, 60], [0, 50, 80]);
  const mapped = axis.interval({ startM: 15, endM: 45 });
  const observations = [
    { visit: "first", id: "survey", field: "surface", startM: 25, endM: 65, value: false },
  ];
  const [coverage] = resolveObservations([{ id: "first", lengthM: 80 }], observations);
  const profile = analyzeProfile(
    [
      { m: 0, x: 0, y: 0, z: 0 },
      { m: 50, x: 30, y: 0, z: 40 },
      { m: 80, x: 60, y: 0, z: 40 },
    ],
    { grade: 0.05 },
  );
  const source = {
    id: "A",
    version: "one",
    frame: "yard",
    xy: [
      [0, 0],
      [60, 0],
    ],
  } as const;
  const target = { ...source, id: "B", version: "two" };
  const [run] = correspondLines(source, [target], { stepM: 5, radiusM: 2 }).runs;
  const hit = { source: source.id, frame: source.frame, visit: "first", atM: 30 };
  const crossing = transferCrossing(hit, [{ ...run, visit: "first", targetVisit: "later", lateralM: 0 }], {
    uncertaintyM: 1,
  });
  const old = {
    version: "one",
    frame: "yard",
    units: "m",
    visits: [{ id: "first", source: "A", fractions: [0, 1], vertexFractions: [0, 1], xy: source.xy }],
  } as const;
  const [plan] = planEdits(
    old,
    { ...old, version: "two" },
    [{ id: "gravel", source: "A", visit: "first", scope: "visit", fractions: [0.1, 0.3] }],
    { maxDriftM: 1, includeVertices: true },
  );
  const road = { source: "A", level: 1, occurrence: 0, from: "a", to: "b", lengthM: 60, forward: 10 };
  const result = directedItinerary(
    { version: "one", roads: [road] },
    [{ ...road, start: 0.25, end: 0.75 }],
    { version: "one" },
  );
  const pool = diverseRoutes([
    { id: "A", score: 2, spans: [{ key: "A", lengthM: 60, start: 0.25, end: 0.75 }] },
  ]);
  return [
    mapped.start.drivenM,
    mapped.end.drivenM,
    coverage.coveredM,
    profile.knownM,
    crossing.state,
    plan.accepted,
    result.routes[0].lockedM,
    pool.routes[0].metres,
  ];
}
