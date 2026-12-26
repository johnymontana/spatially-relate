/** The Time tab: the stored timetable, moving.
 *
 * `gtfs-to-graph --time-expanded` puts the timetable itself in the graph:
 * one `(:StopTime)` per scheduled call, `RIDE` to the vehicle's next call,
 * `WAIT` to the next departure at the same stop (`docs/conventions.md`).
 * This tab reads those calls once and shows them two ways:
 *
 * - **The service day** — every trip as a vehicle with a fading trail,
 *   moved by a clock you can scrub and play.
 * - **The space-time cube** — the same graph drawn literally, with time as
 *   height: a `RIDE` slants upward along the street, a `WAIT` is a vertical
 *   step at a stop, and a column stands at every stop the window touches.
 *   A journey is a path that only ever climbs. */

import { LineLayer, PathLayer, ScatterplotLayer } from "@deck.gl/layers";
import { TripsLayer } from "@deck.gl/geo-layers";
import type * as maplibregl from "maplibre-gl";
import { rgb, type DeckLayers, type RGB } from "./deck";
import { LAYER_COLORS } from "./map";
import type { StoreClient, Timetable, Trip } from "./store/client";
import { setCursor } from "./cursor";
import {
  connections,
  earliestArrivals,
  footpaths,
  journey,
  type Arrival,
  type Connection,
  type Footpaths,
  type Leg,
} from "./transit";

export interface TimeContext {
  coverage: () => import("./store/timetable").TimetableCoverage | undefined;
  client: StoreClient;
  map: maplibregl.Map;
  deck: () => DeckLayers | null;
  status: (text: string, kind?: "" | "ready" | "error") => void;
  fail: (what: string, e: unknown) => void;
  ensureLoaded: (names: string[]) => Promise<number>;
}

/** Seconds of trail behind each vehicle. */
const TRAIL_S = 420;
/** Metres of height per second in the cube: an hour stands 1.8 km tall. */
const CUBE_M_PER_S = 0.5;
/** Soon to late: how long a stop took to reach, as a share of the budget. */
const REACH_RAMP: RGB[] = [
  [253, 231, 87],
  [154, 214, 105],
  [64, 182, 173],
  [59, 130, 189],
  [120, 94, 200],
];

/** A timetable no longer than this is a plan, not a service day (a
 * fleet of robots crossing a building, say): it plays near real time,
 * with a short trail and a clock that counts seconds. */
const PLAN_S = 900;
/** How much slower a plan plays than the speed picked for a service day. */
const PLAN_SLOWDOWN = 30;

function el<T extends HTMLElement = HTMLElement>(id: string): T {
  return document.getElementById(id) as T;
}

/** `HH:MM` for seconds since midnight (hours run past 24 on a service day). */
export function clock(seconds: number): string {
  const h = Math.floor(seconds / 3600);
  const m = Math.floor((seconds % 3600) / 60);
  return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}`;
}

/** `M:SS` for a plan's seconds since its start. */
export function stopwatch(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

function routeColor(route: string): RGB {
  let h = 0;
  for (const c of route) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return rgb(LAYER_COLORS[h % LAYER_COLORS.length]);
}

export class TimeView {
  private table: Timetable | null = null;
  private now = 0;
  private playing = 0;
  private cube = false;
  /** The timetable is a short plan (see `PLAN_S`). */
  private plan = false;

  // Reach by transit: the timetable's connections, the stop it starts
  // from, where a journey goes, and the pick the map click answers.
  private conns: Connection[] = [];
  private walks: Footpaths = new Map();
  private origin: string | null = null;
  private dest: string | null = null;
  private pick: ((stop: string) => void) | null = null;
  /** The last reach computed (for the tests and the info line). */
  private arrivals: Map<string, Arrival> = new Map();
  /** The reach at each step of the day (an hour; a twelfth of a plan):
   * what the bars count and the small multiples draw. */
  private daySteps: Array<{ t: number; arrivals: Map<string, Arrival> }> = [];

  /** The time as the tab shows it: a clock for a day, a stopwatch for a plan. */
  private shown(seconds: number): string {
    return this.plan ? stopwatch(seconds) : clock(seconds);
  }

  constructor(private ctx: TimeContext) {
    el("time-load").addEventListener("click", () => void this.load());
    el("time-play").addEventListener("click", () => this.toggle());
    el("time-clock").addEventListener("input", () => {
      this.pause();
      this.now = Number(el<HTMLInputElement>("time-clock").value);
      this.draw();
    });
    el("time-cube").addEventListener("click", () => this.setCube(!this.cube));
    for (const id of ["time-speed", "time-window"]) {
      el(id).addEventListener("change", () => this.draw());
    }
    el("transit-pick").addEventListener("click", () => this.pickStop("origin"));
    el("transit-journey").addEventListener("click", () => this.pickStop("dest"));
    el("transit-clear").addEventListener("click", () => this.clearReach());
    el("transit-budget").addEventListener("change", () => {
      this.renderDay();
      this.draw();
    });
  }

  // --- Reach by transit -------------------------------------------------------

  /** True while the tab is waiting for a click on a stop. */
  wantsClick(): boolean {
    return this.pick !== null;
  }

  /** Hand the tab the map click it was waiting for: the nearest stop. */
  click(at: { lng: number; lat: number }): void {
    const table = this.table;
    if (!table || !this.pick) return;
    let best: string | null = null;
    let d = Infinity;
    for (const [key, place] of Object.entries(table.places)) {
      const dd = (place.at[0] - at.lng) ** 2 + (place.at[1] - at.lat) ** 2;
      if (dd < d) {
        d = dd;
        best = key;
      }
    }
    const done = this.pick;
    this.pick = null;
    setCursor(this.ctx.map, "");
    if (best) done(best);
  }

  cancelPick(): void {
    if (!this.pick) return;
    this.pick = null;
    setCursor(this.ctx.map, "");
  }

  private pickStop(which: "origin" | "dest"): void {
    this.ctx.status(
      which === "origin"
        ? "click the stop the rider leaves from (Esc cancels)"
        : "click the stop the journey goes to (Esc cancels)",
    );
    setCursor(this.ctx.map, "crosshair");
    this.pick = (stop) => {
      if (which === "origin") this.reachFrom(stop);
      else this.journeyTo(stop);
    };
  }

  private budget(): number {
    return Number(el<HTMLSelectElement>("transit-budget").value) * 60;
  }

  /** Start the reach at a stop (the tests and a tour step call this). */
  reachFrom(stop: string, budgetMinutes?: number): void {
    if (!this.table?.places[stop]) return;
    if (budgetMinutes) el<HTMLSelectElement>("transit-budget").value = String(budgetMinutes);
    this.origin = stop;
    this.dest = null;
    el<HTMLButtonElement>("transit-journey").disabled = false;
    el<HTMLButtonElement>("transit-clear").disabled = false;
    this.renderDay();
    this.draw();
  }

  /** Draw the journey from the origin to a stop, leaving at the clock's time. */
  journeyTo(stop: string): void {
    if (!this.origin) return;
    this.dest = stop;
    this.draw();
  }

  /** The reach at the clock's time, as the tests read it: the stops
   * reached with their arrival times, and the journey's legs if one is
   * asked for. */
  get reach(): { stops: Array<[string, number]>; legs: Leg[] | null } {
    return {
      stops: [...this.arrivals].map(([stop, a]) => [stop, a.at]),
      legs: this.dest ? journey(this.arrivals, this.dest) : null,
    };
  }

  private clearReach(): void {
    this.origin = null;
    this.dest = null;
    this.arrivals = new Map();
    this.cancelPick();
    const deck = this.ctx.deck();
    deck?.set("time:reach", null);
    deck?.set("time:journey", null);
    el("transit-day").textContent = "";
    el("transit-multiples").textContent = "";
    this.daySteps = [];
    el("transit-info").textContent = "";
    el<HTMLButtonElement>("transit-journey").disabled = true;
    el<HTMLButtonElement>("transit-clear").disabled = true;
  }

  /** The bars: how many stops the origin reaches leaving at each step of
   * the day (an hour; a twelfth of a short plan). Click one to go there. */
  private renderDay(): void {
    const bars = el("transit-day");
    bars.textContent = "";
    const table = this.table;
    if (!table || !this.origin) return;
    const step = this.plan ? Math.max(1, (table.last - table.first) / 12) : 3600;
    const start = this.plan ? table.first : Math.floor(table.first / 3600) * 3600;
    const counts: Array<[number, number]> = [];
    this.daySteps = [];
    for (let t = start; t <= table.last; t += step) {
      const reached = earliestArrivals(this.conns, this.walks, this.origin, t, this.budget());
      counts.push([t, reached.size - 1]);
      this.daySteps.push({ t, arrivals: reached });
    }
    this.renderMultiples();
    const most = Math.max(1, ...counts.map((c) => c[1]));
    for (const [t, n] of counts) {
      const bar = document.createElement("button");
      bar.style.height = `${Math.max(4, (n / most) * 100)}%`;
      bar.title = `leaving at ${this.shown(t)}: ${n.toLocaleString()} stops`;
      bar.dataset.at = String(t);
      bar.dataset.stops = String(n);
      bar.addEventListener("click", () => {
        this.pause();
        this.now = t;
        this.draw();
      });
      bars.appendChild(bar);
    }
  }

  /** Small multiples: one miniature map per step of the day, all on one
   * extent (everything reached at any step), each showing the stops
   * reached leaving then, coloured by the share of the budget they took.
   * Side by side they show what the animation shows in time: the reach
   * swelling with the morning service and shrinking at night. A click
   * sets the clock. */
  private renderMultiples(): void {
    const grid = el("transit-multiples");
    grid.textContent = "";
    const table = this.table;
    if (!table || !this.origin || this.daySteps.length === 0) return;
    // One extent for every panel: all the stops reached at any step.
    let west = Infinity;
    let east = -Infinity;
    let south = Infinity;
    let north = -Infinity;
    for (const { arrivals } of this.daySteps) {
      for (const stop of arrivals.keys()) {
        const at = table.places[stop]?.at;
        if (!at) continue;
        west = Math.min(west, at[0]);
        east = Math.max(east, at[0]);
        south = Math.min(south, at[1]);
        north = Math.max(north, at[1]);
      }
    }
    if (!Number.isFinite(west)) return;
    // Square panels of true shape: a degree of longitude is shorter.
    const k = Math.cos((((south + north) / 2) * Math.PI) / 180);
    const span = Math.max((east - west) * k, north - south, 1e-6) * 1.12;
    const [cx, cy] = [(west + east) / 2, (south + north) / 2];
    const SIZE = 148; // canvas pixels: about 74 CSS pixels at 2x
    const place = (at: [number, number]): [number, number] => [
      SIZE / 2 + (((at[0] - cx) * k) / span) * SIZE,
      SIZE / 2 - ((at[1] - cy) / span) * SIZE,
    ];
    const budget = this.budget();
    const stops = Object.values(table.places);
    for (const { t, arrivals } of this.daySteps) {
      const figure = document.createElement("figure");
      figure.dataset.at = String(t);
      figure.dataset.stops = String(arrivals.size - 1);
      figure.title = `leaving at ${this.shown(t)}: ${(arrivals.size - 1).toLocaleString()} stops`;
      const canvas = document.createElement("canvas");
      canvas.width = SIZE;
      canvas.height = SIZE;
      const g = canvas.getContext("2d");
      if (g) {
        // Every stop the timetable has, faintly: where the service could go.
        g.fillStyle = "rgba(139, 152, 169, 0.28)";
        for (const s of stops) {
          const [x, y] = place(s.at);
          if (x >= 0 && x <= SIZE && y >= 0 && y <= SIZE) g.fillRect(x - 0.75, y - 0.75, 1.5, 1.5);
        }
        for (const [stop, a] of arrivals) {
          const at = table.places[stop]?.at;
          if (!at) continue;
          const [x, y] = place(at);
          const share = Math.min(0.999, (a.at - t) / budget);
          const c = REACH_RAMP[Math.floor(share * REACH_RAMP.length)];
          g.fillStyle = stop === this.origin ? "#ffffff" : `rgb(${c[0]}, ${c[1]}, ${c[2]})`;
          g.beginPath();
          g.arc(x, y, stop === this.origin ? 4.5 : 2.8, 0, 2 * Math.PI);
          g.fill();
        }
      }
      const caption = document.createElement("figcaption");
      const when = document.createElement("span");
      when.textContent = this.shown(t);
      const count = document.createElement("span");
      count.textContent = String(arrivals.size - 1);
      caption.append(when, count);
      figure.append(canvas, caption);
      figure.addEventListener("click", () => {
        this.pause();
        this.now = t;
        this.draw();
      });
      grid.appendChild(figure);
    }
  }

  /** The reach at the clock's time: every stop reached, coloured by how
   * much of the budget it took, and the journey when one is asked for.
   * In the cube a stop floats at the time it is reached. */
  private drawReach(deck: DeckLayers, table: Timetable, z: (t: number) => number): void {
    if (!this.origin) return;
    const budget = this.budget();
    this.arrivals = earliestArrivals(this.conns, this.walks, this.origin, this.now, budget);
    const dots = [...this.arrivals]
      .map(([stop, a]) => ({ stop, at: table.places[stop]?.at, t: a.at }))
      .filter((d) => d.at);
    deck.set(
      "time:reach",
      new ScatterplotLayer<(typeof dots)[number]>({
        id: "time:reach",
        data: dots,
        getPosition: (d) => [d.at![0], d.at![1], z(d.t)],
        getFillColor: (d) => {
          if (d.stop === this.origin) return [255, 255, 255, 255];
          const share = Math.min(0.999, (d.t - this.now) / budget);
          return [...REACH_RAMP[Math.floor(share * REACH_RAMP.length)], 235] as [
            number,
            number,
            number,
            number,
          ];
        },
        getLineColor: [13, 17, 23, 255],
        stroked: true,
        lineWidthMinPixels: 1,
        radiusUnits: "pixels",
        getRadius: (d) => (d.stop === this.origin ? 8 : 5),
        updateTriggers: { getPosition: [this.now, this.cube], getFillColor: [this.now, budget] },
      }),
    );
    for (const id of ["transit-day", "transit-multiples"]) {
      for (const cell of Array.from(el(id).children) as HTMLElement[]) {
        const at = Number(cell.dataset.at);
        const next = Number(
          (cell.nextElementSibling as HTMLElement | null)?.dataset.at ?? Infinity,
        );
        cell.classList.toggle("now", this.now >= at && this.now < next);
      }
    }
    const name = (stop: string): string => table.places[stop]?.name ?? stop;
    let words =
      `From ${name(this.origin)} at ${this.shown(this.now)}: ` +
      `${(this.arrivals.size - 1).toLocaleString()} stops within ${budget / 60} min.`;
    const coverage = this.ctx.coverage();
    if (coverage && coverage.state !== "complete") {
      words += " Based on " + coverage.timedTrips.toLocaleString() + " of " +
        coverage.trips.toLocaleString() + " scheduled trips.";
    }
    const legs = this.dest ? journey(this.arrivals, this.dest) : null;
    if (this.dest && !legs) {
      words += coverage && coverage.state !== "complete"
        ? ` No journey to ${name(this.dest)} in the available calls. Other services may be missing.`
        : ` ${name(this.dest)} is not reached in that time.`;
    }
    const path: Array<[number, number, number]> = [];
    if (legs) {
      const said: string[] = [];
      for (const leg of legs) {
        if (leg.kind === "ride" && leg.trip !== undefined && leg.calls) {
          const trip = table.trips[leg.trip];
          for (let i = leg.calls[0]; i <= leg.calls[1]; i++) {
            path.push([trip.path[i][0], trip.path[i][1], z(trip.times[i])]);
          }
          said.push(
            `ride ${trip.route || trip.key} ${this.shown(leg.dep)} ${name(leg.from)} → ` +
              `${this.shown(leg.arr)} ${name(leg.to)}`,
          );
        } else {
          const [a, b] = [table.places[leg.from]?.at, table.places[leg.to]?.at];
          if (a && b) path.push([a[0], a[1], z(leg.dep)], [b[0], b[1], z(leg.arr)]);
          said.push(`walk ${Math.round((leg.arr - leg.dep) / 60)} min to ${name(leg.to)}`);
        }
      }
      const arrive = this.arrivals.get(this.dest!)!.at;
      words += ` To ${name(this.dest!)}: ${said.join("; ")} — arriving ${this.shown(arrive)}.`;
    }
    deck.set(
      "time:journey",
      path.length >= 2
        ? new PathLayer<{ path: Array<[number, number, number]> }>({
            id: "time:journey",
            data: [{ path }],
            getPath: (d) => d.path,
            getColor: [255, 255, 255, 255],
            widthUnits: "pixels",
            getWidth: 5,
            billboard: true,
            capRounded: true,
            jointRounded: true,
            updateTriggers: { getPath: [this.now, this.cube, this.dest] },
          })
        : null,
    );
    el("transit-info").textContent = words;
  }

  /** Trips in the timetable (zero until it is read). */
  get tripCount(): number {
    return this.table?.trips.length ?? 0;
  }

  /** The store changed: drop what was read from the old one. */
  reset(): void {
    this.pause();
    this.table = null;
    this.ctx.deck()?.clear("time:");
    if (this.cube) this.setCube(false);
    el("time-controls").hidden = true;
    el("time-info").textContent = "";
    this.conns = [];
    this.walks = new Map();
    this.clearReach();
  }

  /** Read the timetable (loading its pack parts first) and start at the
   * first departure. */
  private async load(): Promise<void> {
    try {
      this.ctx.status("reading the timetable…");
      await this.ctx.ensureLoaded(["StopTime", "Stop", "AT", "TRANSFER"]);
      const table = await this.ctx.client.trips();
      if (table.trips.length === 0) {
        this.ctx.status(
          this.ctx.coverage()?.state === "empty" ? "No scheduled trips for this service day. Choose a date covered by the feed." :
          this.ctx.coverage() ? "No playable trips in this build. Check the timetable coverage." :
          "this store has no timetable: import a GTFS feed with time-expanded on " +
            "(gtfs-to-graph --time-expanded)",
          "error",
        );
        return;
      }
      this.table = table;
      this.conns = connections(table.trips);
      this.walks = footpaths(table.transfers);
      this.now = table.first;
      this.plan = table.last - table.first <= PLAN_S;
      const slider = el<HTMLInputElement>("time-clock");
      slider.min = String(table.first);
      slider.max = String(table.last);
      slider.step = this.plan ? "1" : "30";
      // The speeds on offer are multiples of real time: a plan's are small.
      for (const option of Array.from(el<HTMLSelectElement>("time-speed").options)) {
        option.dataset.day ??= option.textContent ?? "";
        option.textContent = this.plan
          ? `${Number(option.value) / PLAN_SLOWDOWN}× real time`
          : option.dataset.day;
      }
      el("time-controls").hidden = false;
      const calls = table.calls;
      el("time-info").textContent =
        `${table.trips.length.toLocaleString()} trips, ${calls.toLocaleString()} calls, ` +
        `${this.shown(table.first)} to ${this.shown(table.last)}.` +
        (this.ctx.coverage() ? " Positions interpolate between scheduled calls in agency time." : "");
      this.draw();
      this.ctx.status("timetable read: press play", "ready");
    } catch (e) {
      this.ctx.fail("reading the timetable", e);
    }
  }

  private speed(): number {
    return Number(el<HTMLSelectElement>("time-speed").value) / (this.plan ? PLAN_SLOWDOWN : 1);
  }

  /** The cube's window: this many seconds, starting at the clock. A
   * plan is shown whole, from its start. */
  private window(): number {
    if (this.plan && this.table) return this.table.last - this.table.first;
    return Number(el<HTMLSelectElement>("time-window").value) * 60;
  }

  private toggle(): void {
    if (this.playing) this.pause();
    else this.play();
  }

  private play(): void {
    if (!this.table) return;
    const table = this.table;
    el("time-play").textContent = "❚❚ Pause";
    let last = performance.now();
    const frame = (at: number): void => {
      this.now += ((at - last) / 1000) * this.speed();
      last = at;
      if (this.now > table.last) this.now = table.first;
      this.draw();
      this.playing = requestAnimationFrame(frame);
    };
    this.playing = requestAnimationFrame(frame);
  }

  private pause(): void {
    cancelAnimationFrame(this.playing);
    this.playing = 0;
    el("time-play").textContent = "▶ Play";
  }

  /** Flat and animated, or tilted with time as height. `tilt` moves the
   * camera to suit (a tour step sets its own view). */
  private setCube(on: boolean, tilt = true): void {
    this.cube = on;
    el("time-cube").setAttribute("aria-pressed", String(on));
    el("time-window").hidden = !on || this.plan;
    if (tilt) this.ctx.map.easeTo(on ? { pitch: 62, bearing: -24 } : { pitch: 0, bearing: 0 });
    this.draw();
  }

  /** Show the timetable at a clock time, as the moving day or as the cube
   * (a tour step): reads it first if needed, and runs the day's clock. */
  async show(at: number, cube: boolean): Promise<void> {
    if (!this.table) await this.load();
    if (!this.table) return;
    this.pause();
    this.now = Math.min(Math.max(at, this.table.first), this.table.last);
    this.setCube(cube, false);
    if (!cube && !matchMedia("(prefers-reduced-motion: reduce)").matches) this.play();
    // A step that shows the timetable starts without another step's reach.
    this.clearReach();
  }

  /** Take the timetable off the map; what was read stays read. */
  hide(): void {
    this.pause();
    this.ctx.deck()?.clear("time:");
    this.cube = false;
    el("time-cube").setAttribute("aria-pressed", "false");
    el("time-window").hidden = true;
  }

  private draw(): void {
    const deck = this.ctx.deck();
    const table = this.table;
    if (!deck || !table) return;
    el<HTMLInputElement>("time-clock").value = String(Math.round(this.now));
    el("time-now").textContent = this.shown(this.now);
    if (this.cube) this.drawCube(deck, table);
    else this.drawDay(deck, table);
    // In the cube a reached stop sits at the height of the time it is
    // reached; flat, on the ground.
    const from = this.plan ? table.first : this.now;
    const perSecond = this.plan ? this.planRise(table) : CUBE_M_PER_S;
    this.drawReach(deck, table, (t) => (this.cube ? (t - from) * perSecond : 0));
  }

  /** Metres of height per second for a plan's cube: the whole plan
   * stands about half as tall as the ground it covers is wide, whatever
   * its length in time and its size on the floor. */
  private planRise(table: Timetable): number {
    let west = Infinity;
    let east = -Infinity;
    let south = Infinity;
    let north = -Infinity;
    for (const trip of table.trips) {
      for (const [lon, lat] of trip.path) {
        west = Math.min(west, lon);
        east = Math.max(east, lon);
        south = Math.min(south, lat);
        north = Math.max(north, lat);
      }
    }
    const metresPerDegree = 111_195;
    const across =
      Math.max(
        (east - west) * metresPerDegree * Math.cos((((south + north) / 2) * Math.PI) / 180),
        (north - south) * metresPerDegree,
      ) || 1;
    return (across * 0.5) / Math.max(1, table.last - table.first);
  }

  /** Vehicles on the map at the clock's time. */
  private drawDay(deck: DeckLayers, table: Timetable): void {
    deck.set("time:rides", null);
    deck.set("time:stops", null);
    deck.set("time:floor", null);
    deck.set(
      "time:trips",
      new TripsLayer<Trip>({
        id: "time:trips",
        data: table.trips,
        getPath: (t) => t.path,
        getTimestamps: (t) => t.times,
        getColor: (t) => routeColor(t.route),
        currentTime: this.now,
        trailLength: this.plan ? Math.max(4, (table.last - table.first) * 0.12) : TRAIL_S,
        fadeTrail: true,
        widthMinPixels: 3,
        capRounded: true,
        jointRounded: true,
      }),
    );
    let moving = 0;
    for (const t of table.trips) {
      if (t.times[0] <= this.now && this.now <= t.times[t.times.length - 1]) moving += 1;
    }
    el("time-moving").textContent = `${moving} vehicles moving`;
  }

  /** The time-expanded graph, with time as height, for the window that
   * starts at the clock. */
  private drawCube(deck: DeckLayers, table: Timetable): void {
    deck.set("time:trips", null);
    // A plan stands whole, from its first call; a day shows a window.
    const from = this.plan ? table.first : this.now;
    const to = from + this.window();
    const perSecond = this.plan ? this.planRise(table) : CUBE_M_PER_S;
    const z = (t: number): number => (t - from) * perSecond;

    // RIDE: each trip's calls inside the window, slanting upward.
    const rides: Array<{ path: Array<[number, number, number]>; color: RGB }> = [];
    // Where the window touches each stop, and over what span of time.
    const stops = new Map<string, { at: [number, number]; lo: number; hi: number }>();
    for (const trip of table.trips) {
      if (trip.times[trip.times.length - 1] < from || trip.times[0] > to) continue;
      const path: Array<[number, number, number]> = [];
      for (let i = 0; i < trip.times.length; i++) {
        const t = trip.times[i];
        if (t < from || t > to) continue;
        path.push([trip.path[i][0], trip.path[i][1], z(t)]);
        const stop = stops.get(trip.stops[i]);
        if (stop) {
          stop.lo = Math.min(stop.lo, t);
          stop.hi = Math.max(stop.hi, t);
        } else {
          stops.set(trip.stops[i], { at: trip.path[i], lo: t, hi: t });
        }
      }
      if (path.length >= 2) rides.push({ path, color: routeColor(trip.route) });
    }
    deck.set(
      "time:rides",
      new PathLayer<(typeof rides)[number]>({
        id: "time:rides",
        data: rides,
        getPath: (r) => r.path,
        // With a reach on screen the timetable steps back: the journey
        // and the stops reached are what is being shown.
        getColor: (r) => [...r.color, this.origin ? 38 : 230] as [number, number, number, number],
        // In pixels: a metre-wide path is a hairline over a city and a
        // slab over a floor plan.
        widthUnits: "pixels",
        getWidth: this.plan ? 3.5 : 2,
        billboard: true,
        updateTriggers: { getPath: [from, to], getColor: this.origin },
      }),
    );
    // WAIT: a column at each stop, from its first call in the window to
    // its last — the chain of waits between successive departures there.
    const columns = [...stops.values()];
    deck.set(
      "time:stops",
      new LineLayer<(typeof columns)[number]>({
        id: "time:stops",
        data: columns,
        getSourcePosition: (s) => [s.at[0], s.at[1], z(s.lo)],
        getTargetPosition: (s) => [s.at[0], s.at[1], z(s.hi)],
        getColor: [230, 237, 243, 110],
        getWidth: 1,
        updateTriggers: { getSourcePosition: from, getTargetPosition: [from, to] },
      }),
    );
    // The stops on the ground, so each column has a foot.
    deck.set(
      "time:floor",
      new ScatterplotLayer<(typeof columns)[number]>({
        id: "time:floor",
        data: columns,
        getPosition: (s) => [s.at[0], s.at[1], 0],
        getFillColor: [230, 237, 243, 160],
        radiusUnits: "pixels",
        getRadius: 2,
      }),
    );
    el("time-moving").textContent =
      `${rides.length} trips between ${this.shown(from)} and ${this.shown(to)}, at ${columns.length} stops`;
  }
}
