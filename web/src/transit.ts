/** Earliest arrival over a stored timetable, in the tab.
 *
 * The timetable the Time tab reads (`(:StopTime)-[:AT]->(:Stop)`, one
 * trip a list of calls) is everything a connection scan needs: a
 * **connection** is one vehicle going from one stop to the next, leaving
 * at one time and arriving at another. Scanned in order of departure,
 * with the walkable `TRANSFER`s between stops, they answer "where can I
 * be by when, leaving here at this time" for every stop at once — the
 * reach of a stop at an hour of the day — and the journey to any one of
 * them. Nothing is written; the store's own `geo-route --mode transit`
 * stores one journey as a `RoutePath`. */

import type { Trip } from "./store/client";

/** One vehicle between two consecutive calls. */
export interface Connection {
  from: string;
  to: string;
  dep: number;
  arr: number;
  /** Index of the trip in the timetable, and of the departing call in it. */
  trip: number;
  i: number;
}

/** Every connection of a timetable, by departure (ties: by arrival). */
export function connections(trips: Trip[]): Connection[] {
  const out: Connection[] = [];
  trips.forEach((trip, t) => {
    for (let i = 0; i + 1 < trip.stops.length; i++) {
      // A dwell is two entries at one stop: not a connection.
      if (trip.stops[i] === trip.stops[i + 1]) continue;
      out.push({
        from: trip.stops[i],
        to: trip.stops[i + 1],
        dep: trip.times[i],
        arr: trip.times[i + 1],
        trip: t,
        i,
      });
    }
  });
  return out.sort((a, b) => a.dep - b.dep || a.arr - b.arr);
}

/** Walkable interchanges: stop → the stops in reach of it, with the
 * seconds the change takes (`TRANSFER.minTransferS`). */
export type Footpaths = Map<string, Array<[string, number]>>;

export function footpaths(rows: Array<[string, string, number]>): Footpaths {
  const out: Footpaths = new Map();
  for (const [a, b, seconds] of rows) {
    if (a === b) continue;
    if (!out.has(a)) out.set(a, []);
    out.get(a)!.push([b, Math.max(0, seconds)]);
  }
  return out;
}

/** How a stop was reached at its earliest time. */
export type Via =
  | { kind: "start" }
  /** Boarded `trip` at connection `enter`, left it after connection `exit`. */
  | { kind: "ride"; enter: Connection; exit: Connection }
  | { kind: "walk"; from: string; seconds: number };

export interface Arrival {
  at: number;
  via: Via;
}

/** The earliest arrival at every stop reachable from `origin` leaving at
 * `t0`, within `budget` seconds (a connection scan with footpaths). */
export function earliestArrivals(
  conns: Connection[],
  walks: Footpaths,
  origin: string,
  t0: number,
  budget: number,
): Map<string, Arrival> {
  const best = new Map<string, Arrival>();
  const deadline = t0 + budget;
  const settle = (stop: string, at: number, via: Via): void => {
    if (at > deadline) return;
    const known = best.get(stop);
    if (known && known.at <= at) return;
    best.set(stop, { at, via });
    // From a stop reached by vehicle (or the start), walk on.
    if (via.kind !== "walk") {
      for (const [other, seconds] of walks.get(stop) ?? []) {
        settle(other, at + seconds, { kind: "walk", from: stop, seconds });
      }
    }
  };
  settle(origin, t0, { kind: "start" });
  // The connection each boarded trip was boarded at.
  const boarded = new Map<number, Connection>();
  // First connection leaving at or after t0.
  let lo = 0;
  let hi = conns.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (conns[mid].dep < t0) lo = mid + 1;
    else hi = mid;
  }
  for (let k = lo; k < conns.length; k++) {
    const c = conns[k];
    if (c.dep > deadline) break;
    let enter = boarded.get(c.trip);
    if (!enter) {
      const here = best.get(c.from);
      if (!here || here.at > c.dep) continue;
      enter = c;
      boarded.set(c.trip, c);
    }
    settle(c.to, c.arr, { kind: "ride", enter, exit: c });
  }
  return best;
}

/** One leg of a journey. */
export interface Leg {
  kind: "ride" | "walk";
  from: string;
  to: string;
  dep: number;
  arr: number;
  /** For a ride: the trip's index and the calls it covers (inclusive). */
  trip?: number;
  calls?: [number, number];
}

/** The journey to `dest` the arrivals describe, first leg first; null
 * when `dest` was not reached. */
export function journey(best: Map<string, Arrival>, dest: string): Leg[] | null {
  const legs: Leg[] = [];
  let stop = dest;
  for (let guard = 0; guard < 10_000; guard++) {
    const here = best.get(stop);
    if (!here) return null;
    if (here.via.kind === "start") return legs.reverse();
    if (here.via.kind === "walk") {
      legs.push({
        kind: "walk",
        from: here.via.from,
        to: stop,
        dep: here.at - here.via.seconds,
        arr: here.at,
      });
      stop = here.via.from;
    } else {
      const { enter, exit } = here.via;
      legs.push({
        kind: "ride",
        from: enter.from,
        to: stop,
        dep: enter.dep,
        arr: exit.arr,
        trip: exit.trip,
        calls: [enter.i, exit.i + 1],
      });
      stop = enter.from;
    }
  }
  return null;
}
