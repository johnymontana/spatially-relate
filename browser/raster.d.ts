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
  /** Axes of a stack of grids, slowest first, such as time and level. The
   * pixels then hold one grid per slice, the last axis varying fastest. */
  axes?: readonly Axis[];
}
/** One extra axis of a stack. At most four per band. */
export interface Axis {
  /** Unique in the band, for example "time" or "level". */
  name: string;
  /** One finite coordinate per slice, strictly increasing or decreasing. */
  values: ArrayLike<number>;
  /** For example "days since 1850-01-01", "hPa" or "1". Never interpreted. */
  units: string;
  /** For example "noleap". Carried as text. No date arithmetic is done. */
  calendar?: string;
}
/** A band as the module normalised it. */
export type OpenBand = Readonly<Required<Omit<Band, "axes">>> & {
  readonly axes?: readonly (Readonly<Omit<Axis, "values">> & { readonly values: readonly number[] })[];
};
export interface Pixels {
  data: Float32Array | Float64Array | Uint8Array | Uint8ClampedArray | Uint16Array | Uint32Array | Int8Array | Int16Array | Int32Array;
  valid?: Uint8Array;
}
export interface TileReader {
  /** Read one tile of one slice. `index` holds the slice along each of the
   * band's axes, in their order. It is absent for a band without axes. */
  readWindow(window: { x: number; y: number; width: number; height: number; signal?: AbortSignal;
    index?: readonly number[] }): Promise<Pixels> | Pixels;
}
export interface Limits {
  tileSize?: number; cacheTiles?: number; maxBytes?: number; maxCells?: number;
}
export type Options = Limits & { signal?: AbortSignal };
export type XY = readonly [number, number];
export type XYZ = readonly [number, number, number];
export type Method = "nearest" | "bilinear";
/** One slice of an axis, by zero-based index or by coordinate. "exact" is the
 * default. "nearest" takes the closest coordinate, ties to the higher index.
 * A value beyond the ends of the axis is refused by both. */
export type Selector = { index: number; value?: never; match?: never } |
  { value: number; match?: "exact" | "nearest"; index?: never };
/** One selector per axis name. An axis of a single slice may be left out. */
export type Select = Readonly<Record<string, Selector>>;
/** WGS84 longitudes are -180..180. A north-up grid also accepts up to 360. */
export interface Points {
  frame: string; points: readonly XY[]; method?: Method; select?: Select;
}
export type Profile = {
  frame: string; line: readonly XY[]; offsetsM?: readonly number[];
  tangents?: readonly (XY | null)[]; method?: Method; select?: Select;
} & ({ stepM: number; stationsM?: never } | { stationsM: readonly number[]; stepM?: never });
export interface Metadata {
  band: OpenBand;
  limits: Required<Limits>;
  usage: { reads: number; decodedBytes: number; peakCacheBytes: number; cells: number };
  resolution: XY;
  /** The slice read along each axis, except the axis of a series. Absent
   * when there is none. */
  selection?: readonly { axis: string; index: number; value: number }[];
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
  select?: Select;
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
/** A run of neighbouring slices of one axis, all of them by default. `range`
 * takes every slice whose coordinate lies in the closed interval, and
 * `indices` the first to the last index, both included. */
export type Along = { axis: string } & (
  { range?: readonly [low: number, high: number]; indices?: never } |
  { indices?: readonly [first: number, last: number]; range?: never });
/** "trend" is the least squares slope per unit of the axis coordinate. */
export type Statistic = "mean" | "min" | "max" | "sum" | "trend";
type Comparison = "greaterThan" | "atLeast" | "lessThan" | "atMost";
/** One comparison with a finite number in the units of the band, such as
 * `{ greaterThan: 35 }`. Decoded values are compared exactly as 64-bit
 * floats. */
export type Threshold = { [K in Comparison]: { readonly [P in K]: number } &
  { readonly [P in Exclude<Comparison, K>]?: never } }[Comparison];
/** Statistics, up to 16 thresholds, or both. `minCount` is how many slices
 * need a value, all of them by default. A trend needs two in any case. */
export type Reduce = { minCount?: number } & (
  { statistics: readonly Statistic[]; thresholds?: readonly Threshold[] } |
  { statistics?: readonly Statistic[]; thresholds: readonly Threshold[] });
/** One entry per point or zone, NaN with fewer than `minCount` valid slices.
 * `count` is the number of valid slices. Only requested statistics appear.
 * `thresholds` follows the order of the request and is absent without any.
 * `passed` is how many of the `count` valid slices pass the threshold. */
export type Reduced = { minCount: number; count: Uint32Array } &
  { [K in Statistic]?: Float64Array } &
  { thresholds?: (Threshold & { passed: Float64Array })[] };
export interface PointSeries {
  frame: string; points: readonly XY[]; method?: Method; select?: Select;
  along: Along; reduce?: Reduce;
  /** Set to false to return a reduction without `values` and `quality`,
   * which are then empty. */
  series?: boolean;
}
export interface ZoneSeries {
  frame: string; zones: Zones["zones"]; minCoverage?: number; weights?: Weights;
  select?: Select; along: Along; reduce?: Reduce;
}
export interface SeriesAxis {
  axis: string;
  /** Index on the axis of the first slice. */
  firstIndex: number;
  /** One per slice. */
  coordinates: Float64Array;
  reduced: Reduced | null;
}
/** Point p and slice s are at `p * coordinates.length + s` of `values` and
 * `quality`. A missing value is NaN with the quality codes of `Samples`. */
export interface PointColumns extends Metadata, SeriesAxis {
  x: Float64Array; y: Float64Array;
  values: Float64Array; quality: Uint8Array;
  /** Share of the points with a value, one per slice. */
  coverage: Float64Array;
  method: Method;
}
/** Zone z and slice s are at `z * coordinates.length + s` of every column.
 * `mean`, `min` and `max` are NaN without data or below `minCoverage`.
 * Reductions, thresholds included, run over `mean`. */
export interface ZoneColumns extends Metadata, SeriesAxis {
  /** `includedAreaM2` is present only with area weights. */
  zones: { id: string; included: number; outside: number; includedAreaM2?: number }[];
  valid: Uint32Array; coverage: Float64Array; validAreaM2: Float64Array;
  mean: Float64Array; min: Float64Array; max: Float64Array;
  method: "pixelCenter"; weights?: "area"; bufferBytes: number;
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
  maxRays: number; offset?: number; select?: Select;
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
export interface HorizonQuery {
  frame: string; datum: string;
  observers: readonly { deck: XYZ; eyeHeightM: number }[];
  /** Absolute points including target elevation. */
  targets: readonly XYZ[];
  stepM: number; curvatureCoefficient?: number;
  canopyM?: number; clearingM?: number;
  completeObstacles?: boolean; maxRays: number; offset?: number; select?: Select;
}
export interface Horizon extends Metadata {
  offset: number; complete: boolean; nextStation: number | null; completeObstacles: boolean;
  rows: {
    observerIndex: number; targetIndex: number; distanceM: number;
    /** Clockwise from the positive Y axis in the projected grid. */
    azimuthDeg: number | null;
    state: "visible" | "blocked" | "unknown";
    reason: "coincident" | "terrainGap" | "blockedEye" | "terrain" | "canopy" |
      "partialModel" | "modelClear";
    groundM: number | null; minimumHeightM: number | null; marginM: number | null;
    minClearanceM: number | null; horizonDeg: number | null;
    crest: { kind: "terrain" | "canopy"; point: XYZ; distanceM: number; groundM: number } | null;
  }[];
}
export interface Raster {
  readonly band: OpenBand;
  points(input: Points, options?: Options): Promise<Samples>;
  profile(input: Profile, options?: Options): Promise<Samples>;
  zones(input: Zones, options?: Options): Promise<Metadata & { zones: Summary[] }>;
  /** Sample positions in every slice of a run along one axis. */
  pointSeries(input: PointSeries, options?: Options): Promise<PointColumns>;
  /** Summarise zones in every slice of a run along one axis. */
  zoneSeries(input: ZoneSeries, options?: Options): Promise<ZoneColumns>;
  visibility(input: SightLines, options?: Options): Promise<Visibility>;
  horizon(input: HorizonQuery, options?: Options): Promise<Horizon>;
}
export function openRaster(spec: Band, pixels: Pixels | TileReader,
  options?: { rasterWasm?: InitInput }): Promise<Raster>;
export function surfaceFromHeight(ground: Samples, height: Samples): {
  values: Float64Array; valid: Uint8Array; units: string; datum: string; sources: OpenBand[];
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
