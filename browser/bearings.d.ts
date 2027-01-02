export type XY = [eastM: number, northM: number];
export type Bearing = {
  /** Named planar metre frame shared by the observations. */
  frame: string;
  origin: readonly [eastM: number, northM: number];
  /** Degrees clockwise from true north. */
  trueDeg: number;
  /** True azimuth of grid north at this origin, in degrees. */
  convergenceDeg: number;
};
export type Crossing = {
  /** Smaller angle between the two lines, in [0, 90] degrees. */
  angleDeg: number;
} & (
  | { kind: "forward"; point: XY; rangesM: [firstM: number, secondM: number] }
  | { kind: "parallel" | "opposite" | "backward"; point: null; rangesM: null }
);
/** Advance rangeM along the grid-corrected direction. */
export function forward(bearing: Bearing, rangeM: number): XY;
/** One side of the uncertainty band perpendicular to the ray at rangeM. */
export function lateralError(rangeM: number, errorDeg: number): number;
/** Closed counterclockwise ring at positive range and nonzero half-angle. */
export function fan(bearing: Bearing, rangeM: number, errorDeg: number): [XY, XY, XY, XY];
/** Strictly forward on both rays. Geometry only, with no quality threshold. */
export function intersect(a: Bearing, b: Bearing): Crossing;
/** Minimise weighted squared cross-track distances. Residuals are positive to the right. */
export function fit(rows: readonly (Bearing & { weight: number })[]): {
  point: XY;
  rangesM: number[];
  residualsM: number[];
} | null;
