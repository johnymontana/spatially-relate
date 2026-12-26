export type EncounterFeature = { id: string; frame: string; geom: string };
export interface Overlay {
  routes: readonly EncounterFeature[];
  targets: readonly EncounterFeature[];
  toleranceM: number;
  clip?: boolean;
}
export interface Encounter {
  route: string; part: number; target: string; occurrence: number;
  frame: string; segment: number; endSegment: number; lengthM: number;
  startM: number; endM: number; startFraction: number; endFraction: number;
  kind: "entry" | "exit" | "touch" | "crossing" | "inside" | "boundary";
  geom?: string;
}
export function interiorMetres(rows: readonly Encounter[]): number;
export type Structure = "bridge" | "tunnel" | "ford" | "culvert" | "none";
export type Finding = "unknown" | "conflict" | { known: Structure };
export interface CrossingAssertion {
  id: string; subject: string; method: string; source: string;
  startM: number; endM: number;
  vertex?: { authority: string; key: string } | null;
  level?: { system: string; value: number } | null;
  elevation?: { datum: string; metres: number } | null;
  structure?: Structure | null; context?: string | null;
}
export interface Crossing {
  pair: readonly [string, string]; occurrence: number; atM: number; lengthM: number;
  toleranceM: number; reverse?: boolean; assertions: readonly CrossingAssertion[];
}
export interface Assessment extends Omit<Crossing, "toleranceM" | "reverse"> {
  topology: "connected" | "separate" | "unknown" | "conflict";
  vertical: "firstAbove" | "secondAbove" | "same" | "unknown" | "conflict";
  structures: [Finding, Finding]; applied: string[]; warnings: string[];
  windowM: [number, number];
}
export type DerivativeRequest = {
  buffer: { features: readonly EncounterFeature[]; radiusM: number };
  union: { features: readonly (EncounterFeature & {group: string})[] };
  clip: { features: readonly EncounterFeature[]; masks: readonly EncounterFeature[] };
  difference: { features: readonly EncounterFeature[]; masks: readonly EncounterFeature[] };
  simplify: { features: readonly EncounterFeature[]; toleranceM: number; preserveShared?: boolean };
};
export interface DerivedPart {
  id: string; geom: string; vertices: number; bytes: number;
  lengthM: number | null; areaM2: number | null; perimeterM: number | null;
  sourcePart?: number; startM?: number; endM?: number; contact?: "inside" | "boundary";
}
export interface DerivativeResult {
  operation: keyof DerivativeRequest;
  frame: string;
  parameters: { radiusM: number | null; toleranceM: number | null; preserveShared: boolean };
  maskIds: string[];
  results: {
    id: string; contributors: string[]; parts: DerivedPart[]; emptyReason: string | null;
    display: null | {
      beforeVertices: number; beforeBytes: number; maxVertexDisplacementM: number;
      retainedReason: "no-safe-reduction" | "shared-boundaries-preserved" | null;
    };
  }[];
}
export interface Crossings {
  deriveGeometry<K extends keyof DerivativeRequest>(operation: K, request: DerivativeRequest[K]): DerivativeResult;
  overlay(input: Overlay): Encounter[];
  overlayWindows(input: Overlay, segments?: number): IterableIterator<{
    segments: number; complete: boolean; rows: Encounter[];
  }>;
  assessCrossing(input: Crossing): Assessment;
}
