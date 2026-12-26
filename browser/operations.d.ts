import type { Counts, RunSummary } from "./index.js";

export interface ReadLimits {
  maxTransferBytes?: number;
  maxFeatures?: number;
  maxDecodedBytes?: number;
}
export interface Progress {
  operationId: number;
  phase: "start" | "fetch" | "decode" | "query" | "write";
  completed: number;
  unit: "operations" | "bytes" | "rows" | "batches";
  total?: number;
}
export interface Rejection {
  row: number;
  layer: string;
  code: "record_decode" | "crs_transform" | "missing_key" | "invalid_geometry" | "geometry_encoding";
  field: "record" | "coordinates" | "key" | "geometry";
  severity: "error";
  hint: string;
}
export interface RejectionPage {
  version: 1;
  total: number;
  counts: Partial<Record<Rejection["code"], number>>;
  entries: Rejection[];
  complete: boolean;
  offset: number;
  limit: number;
  truncated: boolean;
  nextOffset: number | null;
}
export interface Execution {
  operationId: number;
  command: string;
  release?: string;
  networkBytes: number;
  metadataBytes: number;
  uploadBytes: number;
  indexBytes: number;
  reusedBytes: number;
  evictedBytes: number;
  projectedBytes: number;
  transferBytes: number;
  uncompressedBytes: number;
  rowUpperBound: number | null;
  unknown: string[];
  resume?: Record<string,number>;
  totals?: Partial<Counts> & {complete:boolean; warningCount:number; skipped?:number; pairs?:number};
  windows?: (Counts & {warnings:string[]; pairs?:number; run:string; status:string; nextOffset:number|null; skipped:number; warningCount:number;
    rejections?:RejectionPage["counts"]})[];
  skipped?: number;
  rejections?: RejectionPage;
  committed: Partial<Counts> & {rowsSent: number};
  files: {
    source?: string; name?: string; size?: number; rows?: number; phase?: string;
    projectedBytes?: number; transferBytes?: number; uncompressedBytes?: number;
    columns?: string[] | null; schema?: string[]; digest?: string; etag?: string;
  }[];
  indexes: {prefix: string; candidates?: number; skippedFooters?: number; fallback?: string}[];
}
export interface ImportPlan extends Execution { signature: string }
export interface ExecutionError extends Error { execution: Execution }
export class RangeCache {
  constructor(maxBytes?: number);
  readonly size: number;
  connect(): MessagePort;
  clear(): void;
  evict(url: URL | string): void;
}
export interface ExecutionOptions {
  windowSize?: number;
  signal?: AbortSignal;
  onProgress?: (event: Progress) => void;
  limits?: ReadLimits;
  cache?: RangeCache | MessagePort;
  plan?: ImportPlan;
}

export interface ColumnRequest {
  label: string;
  properties?: readonly string[];
  after?: string;
  limit?: number;
  join?: {from: string; type: string};
}
export interface FeaturePage {
  keys: string[]; next: string | null;
  coordinates: Float64Array; ringOffsets: Uint32Array; partOffsets: Uint32Array;
  featureOffsets: Uint32Array; types: Uint8Array;
  units: "degrees" | "m"; frame: string;
  attributes: Record<string, {valid: Uint8Array; values: Float64Array | (string|number|boolean|null)[]}>;
  sources?: string[]; targets?: Uint32Array; distanceM?: Float64Array;
}
export function transferList(page: FeaturePage): ArrayBuffer[];

export interface DerivationScope {
  owner: string; operation: string; partition: string; version: string;
  datasets: Record<string,string>; parameters: string; dependencies?: readonly string[];
  expectedRevision: number; complete: true; fromCount: number; toCount: number; factCount?: number;
}
export interface DerivedFact {
  from: string; to: string; predicate: string; occurrence?: string; evidence?: unknown;
}
export interface DerivationDiff {
  scope: string; previous: number; revision: number;
  added: number; updated: number; removed: number; metadataChanged: boolean;
  affectedKeys: string[]; staleScopes: string[];
}
export interface SourceIdentity {
  label: string; key: string; sourceId: string | null;
  release: string | null; version: string | number | null;
}
export interface MatchProposal {
  source: SourceIdentity; outcome: "unique" | "ambiguous" | "unmatched";
  candidates: {target: SourceIdentity; score: number; compatible: boolean; eligible: boolean;
    distanceM: number; components: Record<string,unknown>}[];
}
export type EnrichReport = RunSummary & {details: {diff?: DerivationDiff; matches?: MatchProposal[]}};
