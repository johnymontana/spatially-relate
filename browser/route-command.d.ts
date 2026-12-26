/** Manifest flag types, narrowed by the mode rules in geo-route::Envelope::opts. */
import type { CommandFlags, RunSummary } from "./index.js";
import type { FailedLeg, Journey, RouteAlternatives, RoutePoint, TrackMatch } from "./routes.js";

type Flags = CommandFlags["geo-route"];
type Street = Pick<Flags, "edge-type" | "node-label" | "profile" | "weight" | "speed-mps"
  | "max-snap-m" | "any-component">;
type Turns = Pick<Flags, "turns" | "turn-penalties">;
type Pins = Pick<Flags, "snap-mode" | "prorate-custom">;
type Output = Pick<Flags, "out" | "no-write">;
type RequiredFlags<K extends keyof Flags> = Required<Pick<Flags, K>>;
type Origin = RequiredFlags<"origin"> | (RequiredFlags<"origins-from"> &
  Pick<Flags, "origins-where" | "origins-limit" | "origins-cursor">);
type Place = RequiredFlags<"snap-label">;
export type AccessLink = {
  key: string; kind: string; source: string; from: string; to: string;
  fromLevel: number; toLevel: number; fromKind: string; toKind: string;
  lengthM: number; seconds: number; penaltyS: number;
  gradePct: number | null; widthM: number | null; curbCm: number | null;
  barrier: boolean | null; stairs: boolean | null; modeAllowed: boolean | null;
  status: "verified" | "unknown" | "blocked"; reason: string; eligible: boolean;
};
type AccessWalk = { status: "verified" | "unknown"; links: AccessLink[]; lengthM: number; seconds: number };
export type ServiceReport = {
  agency: string; revision: string; serviceDate: string; timezone: string;
  coverage: "complete" | "unknown" | "sampled" | "clipped"; coverageSource: "ServiceDay";
  storedCalls: number; eligibleCalls: number; eligibleTransfers: number;
  accessibilitySource: string | null;
  boarding: {point: string; stop: string; seconds: number}[];
  alighting: {point: string; stop: string; seconds: number}[];
  freshness: {
    basis: "scheduled" | "schedule-with-updates"; reason?: string; timestamp?: number;
    source: string | null; ageS: number | null; ttlS?: number; asOf?: number;
    applied: { tripKey: string; timestamp: number; ageS: number; action: "canceled" | "retimed" }[];
    ignored?: Record<string, number>;
  };
};
export type AccessResult = {
  service?: ServiceReport; accessRevision: string | null; departS?: number;
  profile: "walk" | "wheelchair"; from: string; to: string; frame: string; maxWalkS: number;
  review: AccessLink[]; reviewTruncated: boolean;
  linkCounts: Partial<Record<AccessLink["status"], number>>;
} & (({ ok: true; access?: AccessWalk; egress?: AccessWalk; arriveS?: number; transfers?: number;
    legs?: {kind: "access" | "egress" | "wait" | "ride" | "transfer"; from: string; to: string;
      tripKey: string | null; depart: string; arrive: string; departS: number; arriveS: number;
      seconds: number}[];
  } & AccessWalk)
  | { ok: false; reason: string });
interface Requests {
  access: AccessResult;
  waypoints: Journey | FailedLeg;
  alternatives: RouteAlternatives | FailedLeg;
  "match-track": TrackMatch;
}

type Selection = (
  | ({ mode: "access" } & RequiredFlags<"request">)
  | ({ mode: "waypoints" | "alternatives" } & Street & Pins & Turns & RequiredFlags<"request">)
  | ({ mode: "match-track" } & Street & Pins & RequiredFlags<"request">)
  | ({ mode: "pairs" } & Street & Pins & Turns & Output & Pick<Flags, "steps" | "pairs">)
  | ({ mode: "isochrone" } & Street & Output & Origin & RequiredFlags<"bands"> & Pick<Flags, "reachable">)
  | ({ mode: "snap" } & Street & Place)
  | ({ mode: "matrix" } & Street & Place & Pick<Flags, "k">)
  | ({ mode: "nearest-facility" } & Street & Place & RequiredFlags<"facility-label"> & Pick<Flags, "k">)
  | ({ mode: "transit" } & Output & Pick<Flags, "service-date"> & RequiredFlags<"from-stop" | "to-stop" | "depart">)
) & Pick<Flags, "json" | "network-revision" | "coverage">;

// Also catch incompatible options when the caller creates a variable first.
type ForbidOtherFlags<F> = F extends unknown
  ? F & { [K in Exclude<keyof Flags, keyof F>]?: never } : never;
export type RouteFlags = ForbidOtherFlags<Selection>;
export type RouteMode = RouteFlags["mode"];
// A newly shipped native mode must also have a call signature here.
type RequireNone<T extends never> = T;
type MissingModes = RequireNone<Exclude<NonNullable<Flags["mode"]>, RouteMode>>;
type RetiredModes = RequireNone<Exclude<RouteMode, NonNullable<Flags["mode"]>>>;

type CostUnit = "s" | "m" | "custom";
type Line = { type: "LineString"; coordinates: RoutePoint[] };
type Polygon = { type: "Polygon"; coordinates: RoutePoint[][] };
type Position = { type: "Point"; coordinates: RoutePoint };
export type FeatureCollection<Geometry, Properties> = {
  type: "FeatureCollection";
  features: { type: "Feature"; id?: string; geometry: Geometry; properties: Properties }[];
};
type PathProperties = {
  cost: number; unit: CostUnit; originKey: string; destKey: string;
  maneuvers?: import("./routes.js").Maneuver[]; travelCost?: number; turnCost?: number;
  costS?: number; lengthM?: number; distanceM?: number;
};
type Drawings = {
  pairs: FeatureCollection<Line | Position, PathProperties>;
  transit: FeatureCollection<Line | Position, PathProperties & {
    departS: number; arriveS: number; transfers: number; legs: string;
  }>;
  isochrone: FeatureCollection<Polygon, { band: number; unit: CostUnit; nodes: number }>;
};
interface Modes {
  pairs: { pairs: number; paths: number; unreachable: number };
  isochrone: { origins: number; bands: number[]; originsConsidered?: number };
  snap: { features: number; unsnapped?: number };
  matrix: { features: number; k: number };
  "nearest-facility": { places: number; facilities: number; unreachable: number; k: number };
  transit: { stopTimes: number; trips: number; connections: number; footpaths: number } &
    ({ found: true; arriveS: number; transfers: number } | { found: false });
}
type Details<M extends RouteMode> = { mode: M; diagnostics: import("./routes.js").RouteDiagnostics } &
  (M extends "transit" | "access" ? unknown : {
    profile: string; weight: string; unit: CostUnit; frame?: string;
    arcs: number; junctions: number; components: number;
  }) & (M extends keyof Requests ? { result: Requests[M] } : M extends keyof Modes ? Modes[M] : never);

type OutputFor<M extends RouteMode> = M extends keyof Drawings ? { out?: Drawings[M] } : { out?: never };
export type RouteReport<M extends RouteMode> = M extends RouteMode
  ? RunSummary & { tool: "geo-route"; details: Details<M> } & OutputFor<M> : never;
