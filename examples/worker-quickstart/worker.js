import { openSpatial } from "@johnymontana/spatially-relate";
import spatialWasm from "@johnymontana/spatially-relate/spatial.wasm?url";
import relateWasm from "@relate/relate-wasm/relate_bg.wasm?url";
import places from "./places.csv?raw";

async function nearby() {
  const graph = await openSpatial({ spatialWasm, relateWasm });
  try {
    await graph.run("geo-import", { label: "Place", key: "name" }, new File([places], "places.csv"));
    await graph.run("geo-enrich", { from: "Place", predicate: "dwithin", "distance-m": 100 });
    const { rows } = await graph.query(
      "MATCH (:Place {name: $name})-[:NEAR]-(p:Place) RETURN p.name AS nearby ORDER BY nearby",
      { name: "Pioneer Square" }
    );
    return rows.map(row => row.nearby);
  } finally {
    await graph.close();
  }
}

try {
  postMessage({ names: await nearby() });
} catch (error) {
  postMessage({ error: String(error) });
}
