import { openSpatial } from "@johnymontana/spatially-relate";
import spatialWasm from "@johnymontana/spatially-relate/spatial.wasm?url";
import relateWasm from "@relate/relate-wasm/relate_bg.wasm?url";
import places from "./places.csv?raw";

async function moduleResponse(url) {
  const response = await fetch(url);
  const mime = response.headers.get("content-type")?.split(";")[0].trim().toLowerCase();
  if (!response.ok || mime !== "application/wasm") {
    throw Error(url + " returned " + response.status + " " + (mime || "without MIME") +
      ". Check the deployment prefix and serve application/wasm.");
  }
  return response;
}

async function nearby() {
  const [spatial, engine] = await Promise.all([spatialWasm, relateWasm].map(moduleResponse));
  const graph = await openSpatial({ spatialWasm: spatial, relateWasm: engine });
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
