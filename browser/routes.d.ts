import type { Router as Snapshot } from "./generated/relate_geo_web.js";

export type RoutePoint = readonly [number, number];
type Vertex = RoutePoint | readonly [number, number, number];
type Polyline = { type: "LineString"; coordinates: readonly Vertex[] };
type Lines = Polyline | { type: "MultiLineString"; coordinates: readonly (readonly Vertex[])[] };
export interface OrderedLine {
  frame: string;
  geometry: Lines;
  segmentIds?: readonly (string | null)[];
  levels?: readonly (number | null)[];
}
export interface Cut {
  frame: string;
  sourceLengthM: number;
  lengthM: number;
  startFraction: number;
  endFraction: number;
  direction: 1 | -1;
  parts: {
    component: number; geometry: Polyline; startM: number; endM: number;
    spans: { edge: number; segmentId: string | null; startM: number; endM: number;
      startFraction: number; endFraction: number }[];
  }[];
}
export interface ProjectedPoint {
  component: number; edge: number; segmentId: string | null; level: number | null;
  at: RoutePoint; distanceM: number; fraction: number; edgeFraction: number;
  offsetM: number; residualM: number; headingDeg: number;
}
export interface LineOperations {
  corridor(line: OrderedLine, radiusM: number): {
    type: "MultiPolygon"; frame: string; coordinates: RoutePoint[][][];
  };
  substring(line: OrderedLine, start: number, end: number, unit?: "m" | "fraction"): Cut;
  project(line: OrderedLine, points: readonly { at: RoutePoint; level?: number }[], radiusM: number):
    { status: "unique" | "ambiguous" | "unmatched"; candidates: ProjectedPoint[] }[];
}

export type RouteStop = string | RoutePoint;
export interface RoutePin {
  key: string | null; segmentKey: string | null; fraction: number | null;
  approachM: number | null; at: RoutePoint;
}
export interface RouteSegment {
  key: string | null; startFraction: number; endFraction: number; lengthM: number; cost: number;
}
type Shape = Polyline | { type: "Point"; coordinates: RoutePoint };
interface Travel {
  cost: number; unit: "m" | "s" | "custom"; lengthM: number; geometry: Shape;
}
export interface Maneuver {
  incoming: string | null; outgoing: string; via: string | null; at: RoutePoint;
  startFraction: number; roadName: string | null; turnCost: number; travelCost: number;
  unit: "s" | "m" | "custom";
  kind: "depart" | "left" | "right" | "continue" | "u-turn" | "unknown" |
    "enter-roundabout" | "leave-roundabout" | "follow-roundabout";
}
export interface RouteLeg extends Travel {
  maneuvers?: Maneuver[]; travelCost?: number; turnCost?: number;
  index: number; offsetM: number; endM: number;
  from: RoutePin; to: RoutePin; segments: RouteSegment[]; junctions: string[];
}
export interface Journey extends Travel {
  ok: true; profile: string; weight: string; frame: string; legs: RouteLeg[];
}
export interface FailedLeg {
  ok: false; leg: number; stop: number | null;
  reason: "too-few-stops" | "invalid-stop" | "unknown-junction" | "unsnapped" | "unreachable" | "prohibited";
}
interface SearchControl {
  signal?: AbortSignal;
  onProgress?(event: { phase: "alternatives" | "matching"; done: number; total: number }): void;
}
export interface RouteAlternatives {
  ok: true; routes: (Journey & { overlap: number })[];
  attempted: number; rejectedOverlap: number; reason: "requested-count" | "budget" | "search-exhausted";
}
export interface TrackCandidate {
  segmentKey: string | null; fraction: number; residualM: number; at: RoutePoint;
}
export interface TrackMatch {
  scoring?: { calibrated: false; score: "prefix-margin-metres"; maxGapS: number | null;
    maxSpeedMps: number | null; accuracy: boolean; levels: boolean };
  frame: string; lengthM: number;
  parts: {
    component: number;
    samples: (TrackCandidate & { index: number; ambiguous: boolean; alternatives: TrackCandidate[];
      prefixMarginM?: number | null; reviewReason?: "competing-candidates" | null })[];
    intervals: { start: number; end: number; lengthM: number; geometry: Shape;
      reason: "competing-candidates" | null; segments: RouteSegment[] }[];
    gaps: { index: number; reason: "unsnapped" | "no-plausible-transition" | "time-gap" |
      "no-transition-within-time" | "low-accuracy" | "no-level-candidate" }[];
  }[];
}
type LineFeature = { type: "Feature"; geometry: Lines; properties?: unknown };
export type TrackInput = Blob | string | OrderedLine | Lines | LineFeature |
  { type: "FeatureCollection"; features: readonly LineFeature[] };
export interface Router extends Snapshot {
  waypoints(stops: readonly RouteStop[]): Journey | FailedLeg;
  alternatives(stops: readonly RouteStop[], options?: SearchControl & {
    count?: number; maxOverlap?: number; budget?: number;
  }): Promise<RouteAlternatives | FailedLeg>;
  matchTrack(input: TrackInput, options?: SearchControl & {
    candidates?: number; maxJumpM?: number; ambiguityM?: number; radiusM?: number;
    headings?: readonly (readonly (number | null)[])[];
    timesS?: readonly (readonly number[])[];
    accuracyM?: readonly (readonly (number | null)[])[];
    maxGapS?: number; maxSpeedMps?: number;
    levels?: readonly (readonly (number | null)[])[];
    segmentLevels?: Readonly<Record<string, number>>;
  }): Promise<TrackMatch>;
}

interface Costing {
  profile: string; weight: string; unit: "m" | "s" | "custom";
}
export interface RouteDiagnostics {
  schema: 1;
  revision: string | null;
  coverage: "unknown" | "sampled" | "complete" | "clipped";
  coverageSource: "caller";
  outcome: string;
  turnRestrictions: "ignored" | "not-evaluated" | "stored-via-node";
  turnCoverage?: {applied: number; exempt: number; unresolved: number; penalties: number;
    complete: false; unsupported: string[]};
  prohibited?: number;
  accessIncluded: boolean;
  reachedAccessPoints?: number; egressM?: number | null;
  service?: import("./route-command.js").ServiceReport;
  approachM: number | null;
  approximateHull?: boolean;
  outsideExtent: number; ambiguous: number; unsnapped: number; unreachable: number;
  loadMs?: number; gaps?: number; closures?: number; unknownJunctions?: number;
  network?: {
    nodeLabel: string; edgeType: string; frame: string;
    junctions: number; arcs: number; weakComponents: number; directed: true;
    junctionBounds: [number, number, number, number] | null; load: "all-profile-arcs";
  };
  snap?: { method: "edge" | "nearer-end" | "edge-candidates"; maxM: number;
    coordinateComponents: "largest-weak" | "any"; keyComponents: "any"; radiusM?: number };
  profile?: string; weight?: string; unit?: string; speedMps?: number | null;
  timetable?: {
    serviceDate: string | null; dateSource: "caller"; stops: number; trips: number;
    calls: number; callsOmitted: number; connections: number; firstS: number; lastS: number;
    departureS: number; transfers: number; transferPolicy: "minTransferS-else-distance";
    walkMps: number; streetAccess: false; streetEgress: false;
  };
}
export interface NetworkDescription extends Costing {
  diagnostics: RouteDiagnostics;
  nodes: number; arcs: number; components: number; frame: string | null;
  snapMode: "edge" | "junction";
}
export interface ClosureState {
  closed: { from: string; to: string; line: RoutePoint[] }[];
  components: number; componentsBefore: number; cutOff: number; cutOffAt: number[];
}
export interface SnapshotPath {
  type: "Feature";
  geometry: Shape;
  properties: Costing & {
    fromKey: string; toKey: string; lengthM: number; cost: number; junctions: number;
    wkt?: string; search?: "astar" | "dijkstra"; explored?: number[];
    exploredCount?: number; networkJunctions?: number; legs?: RouteLeg[]; frame?: string;
  };
}
export interface Reachability {
  origin: { key: string; at: RoutePoint; snapM: number };
  bands: import("./route-command.js").FeatureCollection<
    { type: "Polygon"; coordinates: RoutePoint[][] }, Costing & { band: number; nodes: number }
  >;
  /** Flat x, y, cost triples. */
  reached: number[];
}
/** Borrows the snapshot. Free the original router when finished. */
export function decodedRouter(router: Router): {
  describe(): NetworkDescription;
  path(fromX: number, fromY: number, toX: number, toY: number): SnapshotPath | null;
  isochrone(x: number, y: number, limits: Float64Array | number[]): Reachability;
  close(x: number, y: number): ClosureState;
  closures(): ClosureState;
  reopen(): ClosureState;
};
