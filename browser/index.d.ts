import type { RejectionPage, Execution, ExecutionOptions, ImportPlan, FeaturePage, ColumnRequest, EnrichReport, DerivationScope, DerivedFact } from "./operations.js";
export * from "./operations.js";
export * from "./coverage.js";
import type { Crossings } from "./crossings.js";
export * from "./crossings.js";
import type { InitInput, RelateDb } from "@relate/relate-wasm";
import type { LineOperations, Router } from "./routes.js";
export * from "./routes.js";
import type { RouteFlags, RouteReport } from "./route-command.js";
export * from "./route-command.js";
import type { CommandFlags } from "./generated/flags.js";
import type { OntologyProfile } from "./ontology/index.js";

export * from "./ontology/index.js";
export type { CommandFlags };
export type { EnrichPredicate, OvertureType, OvertureField } from "./generated/flags.js";
export type Command = keyof CommandFlags;
export const commands: readonly Command[];
export function commandSpec(command: Command): {
  positional: string | null;
  flags: { name: string; kind: "string" | "integer" | "boolean" | "repeatable";
    default?: string | number | boolean | string[] }[];
};

export type Bytes = Uint8Array | ArrayBuffer | Blob;
export type Upload = File | { name: string; bytes: Bytes; format?: string; sidecars?: readonly Upload[] };
export type Files = readonly Upload[] | { name?: string; files: readonly Upload[] };
export type Source = Upload | Files | URL | string;

export interface Counts {
  rowsSent: number;
  nodesCreated: number;
  nodesDeleted: number;
  relationshipsCreated: number;
  relationshipsDeleted: number;
  propertiesSet: number;
  labelsAdded: number;
}
export interface PieceAudit {
  total:number; truncated:boolean; unsupportedTurns:Record<string,number>; turnColumn:boolean|null;
  entries:{segment:string;version:number|null;from:string;to:string;start:number;end:number;
    outcome:"missingReference"|"degenerate"|"closed"|"written";directions?:(1|-1)[];rules?:number[]}[];
}
export interface RunSummary extends Counts {
  tool: Command;
  toolVersion: string;
  hostVersion: string;
  run: string;
  status: "complete" | "window" | "dry-run" | "capacity" | "failed";
  recorded: boolean;
  source: string;
  window: string;
  phases: (Counts & { name: string })[];
  skipped: number;
  warnings: string[];
  nextOffset: number | null;
  continuation: string | null;
  elapsedMs: number;
  details: Record<string, unknown> & { execution?: Execution; pieceAudit?: PieceAudit; rejections?: RejectionPage };
  message: string;
  starters: string[];
  ontologyWarning?: string;
}

export type Inspection =
  | { headline: string; lines: string[]; warnings: string[]; details: Record<string, unknown> & { rejections?: RejectionPage } }
  | { format: "OSM PBF"; nodes: number; ways: number; relations: number }
  | { format: "GTFS"; stops: number; routes: number; trips: number;
      calendarStart: number | null; calendarEnd: number | null; skippedRecords: number };
export interface QueryResult {
  columns: string[];
  rows: Record<string, unknown>[];
  error: null;
  stats: Record<string, number>;
}
type Input<C> = C extends "geo-inspect" | "geo-import" ? Source
  : C extends "overture-to-graph" ? Source | { polygon: object | string }
  : C extends "parcel-to-graph" ? { polygon: object | string }
  : C extends "osm-to-graph" ? Upload
  : C extends "gtfs-to-graph" ? Upload | Files : never;
type Output<C> = C extends "geo-inspect" ? Inspection
  : C extends "geo-describe" ? RunSummary & { details: import("./coverage.js").DescribeDetails }
  : C extends "geo-enrich" ? EnrichReport
  : C extends "geo-export" ? RunSummary & { out: string }
  : RunSummary;
type NonRoute = Exclude<Command, "geo-route">;
type Args<C extends NonRoute> = C extends "geo-inspect" | "geo-import" | "osm-to-graph" | "gtfs-to-graph"
  ? [flags: CommandFlags[C], input: Input<C>, options?: ExecutionOptions]
  : C extends "geo-export"
  ? [flags: CommandFlags[C] & ({ label: string; "rel-type"?: never } | { "rel-type": string; label?: never }),
      input?: undefined, options?: ExecutionOptions]
  : [flags?: CommandFlags[C], input?: Input<C>, options?: ExecutionOptions];
export interface SpatialStore extends LineOperations, Crossings {
  readonly db: RelateDb;
  run<const F extends RouteFlags>(command: "geo-route",
    flags: F & Record<Exclude<keyof F, keyof CommandFlags["geo-route"]>, never>,
    ...args: F extends { mode: "pairs" } ? [csv: Upload | string, options?: ExecutionOptions]
      : [input?: undefined, options?: ExecutionOptions]): Promise<RouteReport<F["mode"]>>;
  run<C extends NonRoute>(command: C, ...args: Args<C>): Promise<Output<C>>;
  plan<C extends "overture-to-graph" | "parcel-to-graph" | "geo-import" | "gtfs-to-graph" | "osm-to-graph">(command: C, flags: CommandFlags[C], input?: Input<C>, options?: Omit<ExecutionOptions,"plan">): Promise<ImportPlan>;
  featurePage(options: ColumnRequest): Promise<FeaturePage>;
  reconcile(flags: Omit<CommandFlags["geo-enrich"],"scope"|"facts">, scope: DerivationScope, facts?: readonly DerivedFact[], options?: ExecutionOptions): Promise<EnrichReport>;
  query(statement: string, params?: Record<string, unknown>): Promise<QueryResult>;
  getOntology(): Promise<Record<string, unknown> | null>;
  refreshOntology(options?: { exact?: boolean }): Promise<Record<string, unknown>>;
  layers(input: Bytes): Promise<{ name: string; label: string }[]>;
  router(flags?: Pick<CommandFlags["geo-route"], "node-label" | "edge-type" | "turns" | "turn-penalties" | "coverage" | "network-revision" | "weight" | "profile" | "max-snap-m" | "any-component" | "speed-mps" | "prorate-custom"> & { "snap-mode"?: "junction" | "edge" }): Promise<Router>;
  close(): Promise<void>;
}

export type SpatialOptions = {
  spatialWasm?: InitInput;
  ontology?: boolean;
  profile?: OntologyProfile;
} & ({
  db?: never;
  uri?: `opfs://${string}`;
  readOnly?: boolean;
  relateWasm?: InitInput;
  engineOptions?: Record<string, unknown>;
} | { db: RelateDb });
export function openSpatial(options?: SpatialOptions): Promise<SpatialStore>;

export interface TrackPart {
  part:number; type:"LineString"; coordinates:[number,number][];
  offsetsM:number[]; startM:number; endM:number; lengthM:number;
}
export function readTrackParts(blob:Blob, options:{
  format:"geojson"|"gpx"; signal?:AbortSignal; spatialWasm?:BufferSource|WebAssembly.Module;
  maxBytes?:number; maxPoints?:number; maxTracks?:number; maxParts?:number;
  part?:number; startM?:number; endM?:number;
}):Promise<TrackPart[]>;
