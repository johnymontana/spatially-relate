import init from "@relate/relate-wasm";
import { openSpatial, readTrackParts } from "@johnymontana/spatially-relate";
import { openRaster } from "@johnymontana/spatially-relate/raster";

async function run({ relateWasm, spatialWasm, rasterWasm, port, source }: MessageEvent["data"]) {
  if (!spatialWasm) {
    await init({ module_or_path: relateWasm });
    return { engine: true };
  }
  const store = await openSpatial({ relateWasm, spatialWasm, ontology: false });
  try {
    if (source) {
      const result = await store.run(
        "overture-to-graph",
        { theme: "buildings", bbox: "-123,45,-122,46" },
        source,
        { cache: port },
      );
      return { nodes: result.nodesCreated, reused: result.details.execution?.reusedBytes };
    }
    const [part] = await readTrackParts(
      new Blob([
        JSON.stringify({
          type: "LineString",
          coordinates: [
            [0, 0],
            [0, 0.001],
          ],
        }),
      ]),
      { format: "geojson", part: 0, startM: 1, endM: 5 },
    );
    if (part.lengthM !== 4) throw Error("Track preview");
    const before = await store.query("MATCH (n:Section) RETURN count(n) AS n");
    const fixtures = [
      [
        "Section",
        "LineString",
        [
          [0, 0],
          [0, 0.001],
        ],
      ],
      [
        "Building",
        "Polygon",
        [
          [
            [0.0001, 0],
            [0.0002, 0],
            [0.0002, 0.001],
            [0.0001, 0.001],
            [0.0001, 0],
          ],
        ],
      ],
    ] as const;
    for (const [label, type, coordinates] of fixtures) {
      const item = { type: "Feature", properties: { id: label }, geometry: { type, coordinates } };
      const file = new File(
        [JSON.stringify({ type: "FeatureCollection", features: [item] })],
        "local.geojson",
      );
      const result = await store.run("geo-import", { label, key: "id" }, file, { windowSize: 1 });
      const totals = result.details.execution?.totals;
      if (!totals?.complete || totals.nodesCreated !== 1) throw Error("Incomplete import");
    }
    const join = await store.run(
      "geo-enrich",
      {
        from: "Section",
        to: "Building",
        predicate: "dwithin",
        geometry: true,
        "distance-m": 20,
        props: ["distanceM"],
      },
      undefined,
      { windowSize: 1 },
    );
    if (join.details.execution?.totals?.pairs !== 1) throw Error("Incomplete join");
    const pairs = await store.query(
      "MATCH (a:Section)-[r:NEAR]->(b:Building) RETURN a.key AS a,b.key AS b,r.distanceM AS m",
    );
    if (!rasterWasm) return pairs.rows;
    const grid = await openRaster(
      {
        source: "test",
        layer: "DEM",
        kind: "ground",
        units: "m",
        frame: "yard",
        datum: "D",
        width: 3,
        height: 3,
        pixel: "center",
        affine: [1, 0, 0, 0, 1, 0],
      },
      { data: new Float32Array(9) },
      { rasterWasm },
    );
    const sight = await grid.visibility({
      frame: "yard",
      datum: "D",
      maxRays: 1,
      toleranceM: 0.1,
      maxGapM: 1,
      observers: [{ stationM: 0, deck: [0, 1, 0], eyeHeightM: 1, headingDeg: 90, fovDeg: 90, rangeM: 10 }],
      targets: [{ id: "roof", points: [[2, 1, 2]] }],
      completeObstacles: true,
    });
    return { before: before.rows[0].n, pairs: pairs.rows, visibility: sight.rows };
  } finally {
    await store.close();
    port?.close();
  }
}
self.onmessage = ({ data }) =>
  run(data).then(
    (value) => postMessage(value),
    (error) => postMessage({ error: String(error) }),
  );
