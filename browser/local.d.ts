import type { InitInput } from "./generated/relate_geo_local.js";
import type { EncounterFeature } from "./crossings.js";
import type { RoutePoint } from "./routes.js";
export type LocalGeometry = {
  type: "Point" | "LineString" | "MultiLineString" | "Polygon" | "MultiPolygon";
  coordinates: readonly unknown[];
};
type FaceGeometry = { type: "MultiPolygon"; coordinates: RoutePoint[][][] };
export function toWkt(geometry: LocalGeometry): string;
export function fromWkt(wkt: string):
  | { type: "Point"; coordinates: RoutePoint }
  | { type: "LineString"; coordinates: RoutePoint[] }
  | { type: "MultiLineString" | "Polygon"; coordinates: RoutePoint[][] }
  | FaceGeometry;
type LocalFeature =
  | (EncounterFeature & { geometry?: never })
  | { id: string; geometry: LocalGeometry; frame?: string; geom?: never };
// The named frame may come from the query or its route/parent.
type FrameFor<K extends string> = { frame: string } | ({ frame?: never } & Record<K, { frame: string }>);
export type LocalFeatures = {
  type: "FeatureCollection";
  features: readonly {
    type: "Feature";
    id: string;
    geometry: LocalGeometry;
    properties?: unknown;
  }[];
};
type Limits = { maxCandidates?: number; maxBytes?: number; maxVertices?: number; signal?: AbortSignal };
export type Approach = {
  target: string;
  component: number;
  occurrence: number;
  startM: number;
  endM: number;
  edge: number;
  endEdge: number;
  startFraction: number;
  endFraction: number;
  closestM: number;
  distanceM: number;
  routePoint: RoutePoint;
  targetPoint: RoutePoint;
};
export interface Local {
  join(
    options: Limits & { left: LocalFeatures; right: LocalFeatures; radiusM: number; frame?: string },
  ): { from: string; to: string; distanceM: number }[];
  proximity(
    options: Limits & FrameFor<"route"> & {
      route: LocalFeature;
      targets: readonly LocalFeature[];
      radiusM: number;
      toleranceM?: number;
    },
  ): Approach[];
  partition<Include extends boolean = false>(
    options: Limits & FrameFor<"parent"> & {
      parent: LocalFeature;
      parts: readonly (LocalFeature & { priority: number })[];
      includeGeometry?: Include;
    },
  ): {
    areaM2: number;
    unclaimedM2: number;
    overlapM2: number;
    parts: { id: string; clippedM2: number; outsideM2: number; overlapM2: number; orphan: boolean }[];
    faces: ({
      owner: string; competing: string[]; ambiguous: boolean; geom: string; areaM2: number;
    } & (Include extends true ? { geometry: FaceGeometry } : { geometry?: never }))[];
  };
}
export function openLocal(options?: { localWasm?: InitInput }): Promise<Local>;
type Vertical = { frame: string; level?: number; height?: readonly [number, number] };
type Layer = { id: string; kind: string; source: string; priority: number };
export function exclusionIndex(
  features: readonly (Vertical &
    Layer & { geometry: LocalFeatures["features"][number]["geometry"]; leftM?: number; rightM?: number })[],
  options: {
    frame: string;
    tileSizeM?: number;
    maxBytes?: number;
    maxCells?: number;
    maxTests?: number;
    signal?: AbortSignal;
  },
): {
  cells: number;
  estimatedBytes: number;
  query(
    batch: readonly (Vertical & { start: RoutePoint; end?: RoutePoint; radiusM?: number })[],
    options?: { signal?: AbortSignal; debug?: boolean },
  ): {
    results: {
      blocker: null | (Layer & { reason: "unknown" | "conflict" | "overlap"; ambiguous: boolean });
      cells?: string[];
      candidates: number;
    }[];
    tests: number;
    peakBytes: number;
    blocked: Uint8Array;
  };
};
