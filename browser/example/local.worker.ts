import { openLocal, exclusionIndex, fromWkt } from "@johnymontana/spatially-relate/local";

async function run({ localWasm, pairOnly = false }: { localWasm?: string; pairOnly?: boolean } = {}) {
  const local = await openLocal({ localWasm });
  const collection = (
    id: string,
    geometry: Parameters<typeof local.join>[0]["left"]["features"][number]["geometry"],
  ) =>
    ({
      type: "FeatureCollection",
      features: [{ type: "Feature", id, geometry }],
    }) as const;
  const pairs = local.join({
    left: collection("Section", {
      type: "LineString",
      coordinates: [
        [0, 0],
        [0, 0.001],
      ],
    }),
    right: collection("Building", {
      type: "Polygon",
      coordinates: [
        [
          [0.0001, 0],
          [0.0002, 0],
          [0.0002, 0.001],
          [0.0001, 0.001],
          [0.0001, 0],
        ],
      ],
    }),
    radiusM: 20,
  });
  if (pairOnly) {
    postMessage({ pairs });
    return;
  }
  const frame = "yard";
  const parent = {
    id: "lodge",
    geometry: fromWkt("POLYGON((0 0,20 0,20 20,0 20,0 0),(8 8,8 12,12 12,12 8,8 8))"),
  };
  const parts = [
    { id: "a", frame, priority: 1, geom: "POLYGON((-2 0,10 0,10 20,-2 20,-2 0))" },
    { id: "b", frame, priority: 1, geom: "POLYGON((6 0,14 0,14 20,6 20,6 0))" },
  ];
  const footprint = local.partition({ frame, parent, parts, includeGeometry: true });
  const visits = local.proximity({
    frame,
    route: { id: "road", geometry: { type: "LineString", coordinates: [[-5, -2], [25, -2], [-5, -2]] } },
    targets: [parent],
    radiusM: 2,
  });
  const index = exclusionIndex(
    [
      {
        id: "drive",
        frame,
        source: "survey",
        kind: "entrance",
        priority: 1,
        leftM: 0.1,
        rightM: 0.1,
        geometry: {
          type: "LineString",
          coordinates: [
            [1, 0],
            [1, 2],
          ],
        },
      },
    ],
    { frame },
  );
  const { blocked } = index.query([{ frame, start: [0, 1], end: [2, 1] }]);
  postMessage(
    {
      pairs,
      area: footprint.areaM2,
      overlap: footprint.overlapM2,
      owner: footprint.faces.find((f) => f.ambiguous)?.owner,
      faces: footprint.faces.map(({ owner, geometry }) => ({ owner, coordinates: geometry.coordinates })),
      visits: visits.map((v) => [Math.round(v.startM), Math.round(v.endM)]),
      blocked,
    },
    [blocked.buffer],
  );
}
self.onmessage = ({ data }) => run(data).catch((error) => postMessage({ error: String(error) }));
