/** Measured values include valid zero and false. Only reported values enter the numerator. */
export interface FieldCoverage {
  total: number;
  known: number;
  inferred: number;
  absent: number;
  zero: number;
  fraction: number | null;
  invalidIntervals: number;
  pieces?: number;
  totalM?: number;
  knownM?: number;
  inferredM?: number;
  absentM?: number;
  lengthFraction?: number | null;
  excluded?: { invalidLengthRows: number; unidentifiedRows: number; ambiguousPieces: number };
}
export interface DescribeDetails extends Record<string, unknown> {
  coverage?: {
    target: string;
    unit: "nodes" | "directed relationships";
    lengthUnit: "m" | null;
    fields: Record<string, FieldCoverage>;
  };
}
export interface RoadIntervals {
  version: 1;
  source: [number, number];
  direction: "forward" | "backward";
  units: { source: "fraction"; local: "fraction"; level: "ordinal"; width: "m"; speed: "source" };
  fields: Partial<Record<"width" | "level" | "roadSurface" | "roadFlags" | "access" | "speed",
    Array<{ local: [number, number] | null; applies: boolean | null; rule: unknown }>>>;
}
