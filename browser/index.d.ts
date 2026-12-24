import type { InitInput, RelateDb } from "@relate/relate-wasm";
import type { Router } from "./generated/relate_geo_web.js";
import type { CommandFlags } from "./generated/flags.js";
import type { OntologyProfile } from "./ontology/index.js";

export * from "./ontology/index.js";
export type { CommandFlags, Router };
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
  details: Record<string, unknown>;
  message: string;
  starters: string[];
  ontologyWarning?: string;
}

export type Inspection =
  | { headline: string; lines: string[]; warnings: string[]; details: Record<string, unknown> }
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
  : C extends "geo-route" ? Upload | string
  : C extends "osm-to-graph" ? Upload
  : C extends "gtfs-to-graph" ? Upload | Files : never;
type Output<C> = C extends "geo-inspect" ? Inspection
  : C extends "geo-export" ? RunSummary & { out: string }
  : C extends "geo-route" ? RunSummary & { out?: { type: "FeatureCollection"; features: unknown[] } }
  : RunSummary;
export interface SpatialStore {
  readonly db: RelateDb;
  run<C extends Command>(command: C, flags?: CommandFlags[C], input?: Input<C>): Promise<Output<C>>;
  query(statement: string, params?: Record<string, unknown>): Promise<QueryResult>;
  getOntology(): Promise<Record<string, unknown> | null>;
  refreshOntology(options?: { exact?: boolean }): Promise<Record<string, unknown>>;
  layers(input: Bytes): Promise<{ name: string; label: string }[]>;
  router(flags?: Pick<CommandFlags["geo-route"], "node-label" | "edge-type" | "weight" | "profile" | "max-snap-m" | "any-component" | "speed-mps">): Promise<Router>;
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
