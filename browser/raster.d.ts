import type { InitInput } from "./generated/relate_geo_raster.js";

/** A WGS84 grid whose columns run along parallels may use -180..180 or 0..360
 * longitudes, span the full circle and reach the poles. Positions are moved by
 * whole turns of longitude onto it, and a full circle joins its last column to
 * its first. */
export interface Band {
  source: string;
  layer: string;
  kind: "ground" | "surface" | "height" | "continuous" | "class";
  frame: string;
  datum: string;
  units: string;
  width: number;
  height: number;
  affine: readonly [number, number, number, number, number, number];
  pixel: "center" | "corner";
  scale?: number;
  offset?: number;
  noData?: number | null;
}
export interface Pixels {
  data: Float32Array | Float64Array | Uint8Array | Uint8ClampedArray | Uint16Array | Uint32Array | Int8Array | Int16Array | Int32Array;
  valid?: Uint8Array;
}
export interface TileReader {
  readWindow(window: { x: number; y: number; width: number; height: number; signal?: AbortSignal }): Promise<Pixels> | Pixels;
}
export interface Limits {
  tileSize?: number; cacheTiles?: number; maxBytes?: number; maxCells?: number;
}
export type Options = Limits & { signal?: AbortSignal };
export type XY = readonly [number, number];
export type XYZ = readonly [number, number, number];
export type Method = "nearest" | "bilinear";
/** WGS84 longitudes are -180..180. A north-up grid also accepts up to 360. */
export interface Points {
  frame: string; points: readonly XY[]; method?: Method;
}
export type Profile = {
  frame: string; line: readonly XY[]; offsetsM?: readonly number[];
  tangents?: readonly (XY | null)[]; method?: Method;
} & ({ stepM: number; stationsM?: never } | { stationsM: readonly number[]; stepM?: never });
export interface Metadata {
  band: Readonly<Required<Band>>;
  limits: Required<Limits>;
  usage: { reads: number; decodedBytes: number; peakCacheBytes: number; cells: number };
  resolution: XY;
}
/** One entry per sample. Each array owns its buffer. A number that is missing
 * is NaN: `quality` is 0 valid, 1 outside the grid, 2 no data, 3 ambiguous
 * tangent, and `valid` is 1 only for quality 0. */
export interface Samples extends Metadata {
  stationM: Float64Array; offsetM: Float64Array;
  x: Float64Array; y: Float64Array; values: Float64Array;
  valid: Uint8Array; quality: Uint8Array; coverage: number;
  lengthM: number | null; validMetres: number[]; stepM: number | null; method: Method;
}
/** "area" weighs each included centre by the area of its cell. In WGS84 that is
 * the exact ellipsoidal area between its parallels and meridians, or between
 * its four corners on a grid at another angle. Coverage, mean, median and
 * percentiles then use those weights. The default "equal" counts every centre
 * once. */
export type Weights = "equal" | "area";
export interface Zones {
  frame: string; minCoverage?: number; percentiles?: readonly number[]; weights?: Weights;
  zones: readonly { id: string; geometries: readonly string[]; exclude?: readonly string[] }[];
}
/** `weights`, `includedAreaM2`, `areaM2`, `std` and `integralM2` are present
 * only with area weights. `coverage` is then validAreaM2 / includedAreaM2 and
 * `mean` is integralM2 / validAreaM2. `values` is null without valid cells,
 * below `minCoverage`, or when area weights meet cells without any area. */
export interface Summary {
  id: string; included: number; valid: number; outside: number; coverage: number;
  validAreaM2: number; method: "pixelCenter"; bufferBytes: number;
  weights?: "area"; includedAreaM2?: number;
  values: null | { histogram: Record<string, number>; areaM2?: Record<string, number> } |
    { min: number; max: number; mean: number; median: number; percentiles: [number, number][];
      std?: number; integralM2?: number };
}
export interface Observer {
  stationM: number; deck: XYZ; eyeHeightM: number;
  headingDeg: number; fovDeg: number; rangeM: number; breakBefore?: boolean;
}
export interface SightLines {
  frame: string; datum: string; observers: readonly Observer[];
  targets: readonly { id: string; points: readonly XYZ[] }[];
  obstacles?: readonly { id: string; owner?: string; geom: string;
    baseM: number; topM: number; certain: boolean }[];
  completeObstacles?: boolean; toleranceM: number; maxGapM: number;
  maxRays: number; offset?: number;
}
export interface View {
  state: "visible" | "blocked" | "outOfView" | "unknown";
  reason: "range" | "heading" | "coincident" | "terrain" | "terrainGap" |
    "obstacle" | "uncertainObstacle" | "modelClear" | "partialModel";
  blocker: string | null; target: string;
}
export interface Visibility extends Metadata {
  offset: number; complete: boolean; nextStation: number | null; incompleteM: XY | null;
  completeObstacles: boolean; resolutionM: XY; rays: number;
  rows: (View & { observerIndex: number; stationM: number })[];
  windows: (View & { startM: number; endM: number; occurrence: number })[];
}
export interface Raster {
  readonly band: Readonly<Required<Band>>;
  points(input: Points, options?: Options): Promise<Samples>;
  profile(input: Profile, options?: Options): Promise<Samples>;
  zones(input: Zones, options?: Options): Promise<Metadata & { zones: Summary[] }>;
  visibility(input: SightLines, options?: Options): Promise<Visibility>;
}
export function openRaster(spec: Band, pixels: Pixels | TileReader,
  options?: { rasterWasm?: InitInput }): Promise<Raster>;
export function surfaceFromHeight(ground: Samples, height: Samples): {
  values: Float64Array; valid: Uint8Array; units: string; datum: string; sources: Band[];
};

export type Grid = Pick<Band, "frame"|"width"|"height"|"affine"|"pixel">;
export interface Window { x:number; y:number; width:number; height:number }
export function cropGrid<T extends Grid>(parent:T, window:Window, actual?:Grid): T;
export function registration(grid:Grid, input:{frame:string; controls:readonly {
  id:string; observed?:XY|null; reference?:XY|null;
}[]}): {
  rows:({id:string; reason:"missing"|"outside"} | {
    id:string; du:number; dv:number; dx:number; dy:number; norm:number; pixels:number
  })[];
  count:number; units:"degrees"|"m"; max:number|null; rmse:number|null;
  pixelMax:number|null; pixelRmse:number|null;
};
type Rings = readonly (readonly XY[])[];
export function planWindows(grid:Grid, geometry:{frame:string} & (
  {type:"Polygon"; coordinates:Rings} | {type:"MultiPolygon"; coordinates:readonly Rings[]}
), options:{blockWidth:number; blockHeight:number; maxWork?:number; maxWindows?:number}):{
  windows:(Window & {id:string; row:number; col:number})[]; atlas:Window|null;
};
export type TerrainTile = Window & { datum:string; bytes:Uint8Array|Uint8ClampedArray };
export function terrariumReader(grid:Band, options:{
  encoding:"terrarium"; stride:3|4; tileSize:number; maxBytes?:number;
  read(window:Window & {signal?:AbortSignal}):TerrainTile|null|Promise<TerrainTile|null>;
}):TileReader;
