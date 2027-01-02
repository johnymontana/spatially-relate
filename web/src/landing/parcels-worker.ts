/** Import the parcels around one drawing into a scratch graph and hand back
 * one record for each footprint. */
import { RelateDb } from "@relate/relate-wasm";
import { importParcels } from "../gen/relate_geo_web.js";
import { parseWkt } from "../geo";
import { LANDING_PARCELS } from "../store/queries";
import type { Place, Ring } from "./model";
import type { Reply } from "./parcels";
import { initDemo } from "./runtime";

const ctx = self as unknown as DedicatedWorkerGlobalScope;

interface Row {
  address: string | null;
  props: Record<string, unknown> & {
    key: string;
    parcelId: string;
    geom?: string;
    loc: { longitude: number; latitude: number };
  };
}

// What the inspector shows. The other columns are not downloaded.
const properties = [
  "parcelId",
  "locality",
  "useClass",
  "totalValue",
  "valueKind",
  "currency",
  "stackSize",
  "rollYear",
  "source",
] as const;

function record({ address, props }: Row): Place {
  const kept: NonNullable<Place["properties"]> = {};
  for (const key of properties) {
    const value = props[key];
    if (typeof value === "string" || typeof value === "number") kept[key] = value;
  }
  if (address) kept.address = address;
  return {
    id: props.key,
    name: address ?? "Parcel " + props.parcelId,
    kind: "parcel",
    at: [props.loc.longitude, props.loc.latitude],
    properties: kept,
    geometry: (props.geom && parseWkt(props.geom)) || undefined,
  };
}

interface Source {
  id: string;
  license_class: string;
  license_url: string;
  attribution: string | null;
}

// On one line, as it goes into the comments of the copied programs.
function credit({ id, license_class, license_url, attribution }: Source) {
  return [`${id} (${license_class})`, attribution, license_url]
    .filter(Boolean)
    .join(", ")
    .replace(/\s+/g, " ");
}

async function read(ring: Ring): Promise<Reply> {
  await initDemo();
  const lng = ring.map(([x]) => x);
  const lat = ring.map(([, y]) => y);
  const db = new RelateDb();
  try {
    const options = {
      release: "latest",
      bbox: [Math.min(...lng), Math.min(...lat), Math.max(...lng), Math.max(...lat)].join(","),
      field: ["address", "locality", "use", "total_value", "value_kind", "currency", "stack"],
    };
    const summary = JSON.parse(await importParcels(db, JSON.stringify(options)));
    if (summary.status !== "complete") throw new Error(summary.message || summary.status);
    const { rows, error } = JSON.parse(db.execute(LANDING_PARCELS));
    if (error) throw new Error(error);
    const { release, sources } = summary.details;
    return { release, credit: sources.map(credit).join(". "), parcels: rows.map(record) };
  } finally {
    db.free();
  }
}

ctx.onmessage = async ({ data }: MessageEvent<Ring>) => {
  const reply = await read(data).catch((error) => ({
    error: error instanceof Error ? error.message : String(error),
  }));
  ctx.postMessage(reply satisfies Reply);
};
