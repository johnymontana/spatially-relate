export type Kind =
  | "cafe"
  | "park"
  | "other"
  | "shop"
  | "food"
  | "building"
  | "green"
  | "address"
  | "parcel"
  | "stop"
  | "junction"
  | "cell"
  | "reach"
  | "route";

export type Ring = [number, number][];

export interface Place {
  id: string;
  name: string;
  kind: Kind;
  at: [number, number];
  properties?: Record<string, string | number | boolean>;
  geometry?: GeoJSON.Geometry;
}

export interface Link {
  id: string;
  from: string;
  to: string;
  type: string;
  metres?: number;
  seconds?: number;
  rank?: number;
  area?: number;
  fraction?: number;
  boundary?: number;
  name?: string;
  geometry?: GeoJSON.Geometry;
}

export type Options = Record<string, string | number | boolean | string[]>;
export type Step =
  | { tool: "geo-import"; file: string; content: string; options: Options }
  | { tool: "geo-enrich"; options: Options }
  | { tool: "geo-route"; options: Options; pairs?: string }
  | { tool: "cypher"; query: string; params: Record<string, unknown> };

export interface Request {
  id: number;
  steps: Step[];
}

/** Rows as stored, before presentation adds display names, H3 boundaries,
 * category icons or clusters. Exports use stable keys, never store-local IDs. */
export interface Snapshot {
  nodes: { id: string; label: string; props: Record<string, unknown> }[];
  edges: {
    from: string;
    fromLabel: string;
    to: string;
    toLabel: string;
    type: string;
    props: Record<string, unknown>;
  }[];
}

export interface Result {
  id: number;
  nodes: Place[];
  edges: Link[];
  ms: number;
  snapshot?: Snapshot;
  error?: string;
}
