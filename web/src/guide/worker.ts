// Import the public entry point from the checkout, even before npm publication.
import { openSpatial, type SpatialStore } from "../../../browser/index.js";
import relateWasm from "@relate/relate-wasm/relate_bg.wasm?url";
import spatialWasm from "../../../browser/generated/relate_geo_web_bg.wasm?url";

async function build(example: string, base: string) {
  async function file(name: string) {
    const response = await fetch(new URL(name, base));
    if (!response.ok) throw Error(`Cannot load ${name} (HTTP ${response.status})`);
    return new File([await response.blob()], name);
  }

  const graph = await openSpatial({ relateWasm, spatialWasm });
  try {
    switch (example) {
      case "counts":
        await graph.run("geo-import", { label: "Poi", key: "name", h3: ["8", "10"] }, await file("downtown-pois.csv"));
        await graph.run("geo-enrich", { from: "Poi", predicate: "dwithin", "distance-m": 400 });
        await graph.run("geo-enrich", { from: "Poi", predicate: "knn", type: "RANKED", k: 2 });
        await graph.run("overture-to-graph", { theme: "transportation" }, await Promise.all([
          file("overture/transportation/type=connector/part-00000.parquet"),
          file("overture/transportation/type=segment/part-00000.parquet"),
        ]));
        break;
      case "zoning":
        await graph.run("geo-import", { label: "Building" }, await file("downtown-buildings.geojson"));
        await graph.run("geo-import", { label: "Zone" }, await file("downtown-zoning.geojson"));
        await graph.run("geo-enrich", { from: "Building", to: "Zone", predicate: "within" });
        break;
      case "streets":
        await graph.run("osm-to-graph", { network: "all" }, await file("osm/contract.osm.pbf"));
        break;
      case "transit": {
        // The two-stop feed from the guide. The time-expanded graph keeps
        // exact departures for routing alongside daily NEXT_STOP summaries.
        const feed = Object.entries({
          stops: "stop_id,stop_name,stop_lat,stop_lon\nS1,First,45.518,-122.677\nS2,Second,45.518,-122.678",
          routes: "route_id,route_short_name,route_long_name,route_type\nR1,1,Blue,3",
          trips: "route_id,service_id,trip_id\nR1,WKDY,T1",
          stop_times: "trip_id,arrival_time,departure_time,stop_id,stop_sequence\nT1,08:00:00,08:00:00,S1,1\nT1,08:02:00,08:02:00,S2,2",
          calendar_dates: "service_id,date,exception_type\nWKDY,20260112,1",
        }).map(([name, text]) => new File([text + "\n"], name + ".txt"));
        await graph.run("gtfs-to-graph", { date: "20260112", "time-expanded": true, "transfer-m": 0 }, feed);
        await graph.run("geo-route", { mode: "transit", "from-stop": "S1", "to-stop": "S2", depart: "07:59" });
        break;
      }
      case "warehouse": {
        const options = { frame: "Warehouse", key: "key", "wkt-column": "wkt" };
        await graph.run("geo-import", { ...options, label: "Shelf" }, await file("warehouse/shelves.csv"));
        await graph.run("geo-import", { ...options, label: "Charger" }, await file("warehouse/chargers.csv"));
        await graph.run("geo-enrich", { from: "Shelf", to: "Charger", predicate: "knn", k: 1, type: "NEAREST" });
        break;
      }
      case "divisions":
        await graph.run("overture-to-graph", { theme: "divisions" }, await Promise.all([
          file("overture/divisions/type=division/part-00000.parquet"),
          file("overture/divisions/type=division_area/part-00000.parquet"),
        ]));
        break;
    }
    return graph;
  } catch (error) {
    await graph.close();
    throw error;
  }
}

let store: SpatialStore | undefined;
self.onmessage = async ({ data }) => {
  try {
    store ??= await build(data.example, data.base);
    const start = performance.now();
    const { columns, rows } = await store.query(data.query,
      data.example === "counts" ? { poi: "Powell's City of Books" } : {});
    self.postMessage({ columns, rows: rows.slice(0, 100), total: rows.length, ms: performance.now() - start });
  } catch (error) {
    self.postMessage({ error: error instanceof Error ? error.message : String(error) });
  }
};
