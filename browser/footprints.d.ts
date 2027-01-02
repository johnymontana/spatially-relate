// SPDX-License-Identifier: Apache-2.0
/** Local projected metres. Callers verify the projection before building the index. */
export type Point = [number, number];
export type MaskFeature = {
  id: string;
  source: string;
  version: string;
  /** MultiPolygon, one shell followed by zero or more holes per member. */
  polygons?: Point[][][];
  /** MultiLineString. Supply exactly one nonempty geometry family. */
  paths?: Point[][];
};
export type FootprintLayer = {
  frame: string;
  version: string;
  outline: Point[];
  features: MaskFeature[];
  tileSizeM?: number;
};
export type FootprintQuery = {
  frame: string;
  start: Point;
  end?: Point;
  radiusM?: number;
  driftM?: number;
  uncertaintyM?: number;
  bufferM?: number;
};
export type FootprintHit = MaskFeature & {
  relation: "touch" | "overlap";
  distanceM: number;
};
export type FootprintResult = {
  frame: string;
  version: string;
  generation: number;
  coverage: "complete" | "unknown";
  diagnostics: string[];
  hits: FootprintHit[];
  ring: Point[];
  tiles: string[];
};
export function footprintIndex(layer: FootprintLayer): {
  query(request: FootprintQuery): FootprintResult;
  /** Tile names are floor(east / tileSizeM),floor(north / tileSizeM). */
  replaceTile(key: string, version: string | null): void;
  /** Any tile change retires previous results. */
  current(result: FootprintResult): boolean;
};
