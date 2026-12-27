import type { OrderedLine, ProjectedPoint, RoutePoint } from "./routes.js";
import type { Samples } from "./raster.js";
type Interval = { startM: number; endM: number };
type Values = ArrayLike<number>;
type Position = { edge: number; edgeFraction: number; horizontalM: number; drivenM: number };
export function measureAxis(
  horizontal: Values,
  driven: Values,
): {
  at(edge: number, fraction: number): Position;
  forward(m: number): Position;
  inverse(m: number): Position;
  interval(range: Interval): { start: Position; end: Position };
  stations(values: Values): number[];
};
export function projectionVisits(
  line: OrderedLine,
  point: RoutePoint,
  candidates: readonly ProjectedPoint[],
  options?: { preferredM?: number; toleranceM?: number; mode?: "all" | "pick" },
): { visits: ProjectedPoint[]; active: ProjectedPoint | null };
type Visit = { id: string; lengthM: number };
export type Observation = Interval & {
  id: string;
  visit: string;
  field: string;
  value: unknown;
  raw?: unknown;
  units?: string;
  priority?: number;
  quality?: string;
  dependencies?: readonly string[];
  method?: string;
  release?: string;
};
type Ranked = Observation & { mapped: unknown; score: number };
type State = "selected" | "negative" | "missing" | "unsupported" | "conflict";
export function resolveObservations(
  visits: readonly Visit[],
  observations: readonly Observation[],
  policy?: {
    map?: (o: Observation) => unknown;
    priority?: (o: Observation) => number;
    resolve?: (best: Ranked[]) => string | undefined;
    fallback?: (state: State, visit: Visit, field: string) => unknown;
  },
): {
  visit: string;
  field: string;
  pieces: (Interval & { state: State; selected: string | null; value: unknown; observations: Ranked[] })[];
  coveredM: number;
  gapM: number;
  qualityM: Record<string, number>;
}[];
export type PhysicalSpan = {
  key: string;
  level?: number;
  start: number;
  end: number;
  lengthM: number;
  locked?: boolean;
};
export function diverseRoutes(
  candidates: readonly { id: string; score: number; spans: readonly PhysicalSpan[] }[],
  options?: { count?: number; maxShare?: number; minUniqueM?: number; maxCandidates?: number },
): {
  routes: { id: string; score: number; metres: number; lockedM: number }[];
  matrix: { sharedM: number; lockedM: number; share: number; optionalShare: number }[][];
  selected: string[];
  rejected: string[];
  truncated: string[];
};
type Sample = { m: number; x: number; y: number; part?: string; valid?: boolean; z?: number };
export function analyzeProfile(
  samples: readonly Sample[] | Samples,
  options: {
    grade: number;
    minimumM?: number;
    bridgeM?: number;
    smoothM?: number;
    apexM?: number;
    minTurnDeg?: number;
    toleranceM?: number;
    frame?: string;
    visits?: readonly (Interval & { id: string })[];
  },
): {
  knownM: number;
  unknownM: number;
  toleranceM: number;
  runs: (Interval & {
    part?: string;
    direction: 1 | -1;
    supportedM: number;
    bridgedM: number;
    visits: string[];
  })[];
  turns: { stationM: number; part?: string; degrees: number; visits: string[] }[];
};

type Pair = readonly [number, number];
type Reference = { id: string; version: string; frame: string; level?: number; xy: readonly RoutePoint[] };
export function correspondLines(
  source: Reference,
  targets: readonly Reference[],
  options: {
    stepM: number;
    radiusM: number;
    ambiguityM?: number;
    maxJumpM?: number;
    maxWork?: number;
    maxRuns?: number;
    signal?: AbortSignal;
  },
): {
  excluded: string[];
  work: number;
  runs: {
    source: string;
    target: string;
    versions: readonly [string, string];
    frame: string;
    from: Pair;
    to: Pair;
    fractions: Pair;
    direction: 1 | -1;
    coverage: number;
    maxM: number;
    medianM: number;
    spacingM: number;
    ambiguous: boolean;
    samples: {
      sourceM: number;
      targetM: number;
      residualM: number;
      alternative: { targetM: number; residualM: number } | null;
    }[];
  }[];
};
type Hit = { frame: string; source: string; visit: string };
type TransferState = "unknown" | "within" | "nearEnd" | "outside";
export function transferCrossing(
  hit: Hit & { atM: number },
  spans: readonly (Hit & { target: string; targetVisit: string; from: Pair; to: Pair; lateralM: number })[],
  options?: { uncertaintyM?: number | null; nearM?: number },
): {
  source: string;
  visit: string;
  state: TransferState | "ambiguous";
  candidates: {
    target: string;
    visit: string;
    state: TransferState;
    overshootM: number;
    lateralM: number;
    interval: Pair | null;
  }[];
};
export type Revision = {
  version: string;
  frame: string;
  units: "m";
  visits: readonly {
    id: string;
    source: string;
    level?: number;
    fractions: Pair;
    xy: readonly RoutePoint[];
    /** Source fractions aligned with xy, in the direction of fractions. */
    vertexFractions?: readonly number[];
    attributes?: Record<string, unknown>;
  }[];
};
export type RangeEdit = {
  id: string;
  source: string;
  visit: string;
  scope: "physical" | "visit";
  fractions: Pair;
  locks?: readonly string[];
  keepDirection?: boolean;
  targets?: readonly string[];
};
export function planEdits(
  previous: Revision,
  next: Revision,
  edits: readonly RangeEdit[],
  options: {
    maxDriftM: number;
    stepM?: number;
    /** Also compare both revisions' mapped vertices. Defaults to false. */
    includeVertices?: boolean;
    signal?: AbortSignal;
    maxSamples?: number;
    matches?: readonly { accepted: true; source: string; target: string; from: Pair; to: Pair }[];
  },
): {
  id: string;
  accepted: boolean;
  conflicts: string[];
  coverage: number;
  pieces: {
    visit: string;
    source: string;
    index: number;
    fractions: Pair;
    from: Pair;
    to: Pair;
    direction: 1 | -1;
    driftM: number[];
  }[];
}[];
type RoadRef = { source: string; occurrence: number; level: number };
type Stop = RoadRef & { start: number; end?: number };
export function reverseItinerary(stops: readonly Stop[]): Stop[];
export function directedItinerary(
  snapshot: {
    version: string;
    roads: readonly (RoadRef & {
      from: string;
      to: string;
      lengthM: number;
      forward?: number | null;
      backward?: number | null;
    })[];
  },
  stops: readonly Stop[],
  options: {
    version: string;
    exclude?: readonly (Stop & { end: number })[];
    minM?: number;
    maxM?: number;
    count?: number;
    maxStates?: number;
    signal?: AbortSignal;
  },
): {
  expanded: number;
  stop?: number;
  source?: string;
  reason?: "lock" | "length" | "disconnected";
  routes: {
    arcs: {
      key: string;
      from: string;
      to: string;
      start: number;
      end: number;
      lengthM: number;
      cost: number;
      locked: boolean;
    }[];
    cost: number;
    lengthM: number;
    lockedM: number;
  }[];
};
