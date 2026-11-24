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

export interface TimeContext {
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
  }

  /** Read the timetable (loading its pack parts first) and start at the
   * first departure. */
  private async load(): Promise<void> {
    try {
      this.ctx.status("reading the timetable…");
      await this.ctx.ensureLoaded(["StopTime", "Stop", "AT"]);
      const table = await this.ctx.client.trips();
      if (table.trips.length === 0) {
        this.ctx.status(
          "this store has no timetable: import a GTFS feed with time-expanded on " +
            "(gtfs-to-graph --time-expanded)",
          "error",
        );
        return;
      }
      this.table = table;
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
      const calls = table.trips.reduce((n, t) => n + t.times.length, 0);
      el("time-info").textContent =
        `${table.trips.length.toLocaleString()} trips, ${calls.toLocaleString()} calls, ` +
        `${this.shown(table.first)} to ${this.shown(table.last)}.`;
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
    if (!cube) this.play();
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
        getColor: (r) => [...r.color, 230] as [number, number, number, number],
        // In pixels: a metre-wide path is a hairline over a city and a
        // slab over a floor plan.
        widthUnits: "pixels",
        getWidth: this.plan ? 3.5 : 2,
        billboard: true,
        updateTriggers: { getPath: [from, to] },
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
