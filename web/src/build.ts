/** The Build tab: compute over the open store, in the tab.
 *
 * - **Reach** — reachability bands around a point, from the store's
 *   street network held in memory (the bridge's `Router`): drop an origin
 *   and drag it, and the bands follow. The search behind the bands can be
 *   played back as it spreads along the streets, and the bands stored as
 *   `(:Isochrone)` nodes through `geo-route` itself.
 * - **Route** — the cheapest path between two points on the same network.
 * - **Relate** — `geo-enrich`: spatial relationships between two labels,
 *   with a dry run that counts before anything is written. */

import * as maplibregl from "maplibre-gl";
import { ScatterplotLayer } from "@deck.gl/layers";
import { setCursor } from "./cursor";
import type { DeckLayers } from "./deck";
import { TOP_ANCHOR } from "./map";
import { anchor } from "./selection";
import { WALKSHED_SCORE } from "./store/queries";
import type { NetworkInfo, Reach, RunSummary, StoreClient, WhatIf } from "./store/client";

/** What the tab needs from the page. */
export interface BuildContext {
  client: StoreClient;
  map: maplibregl.Map;
  deck: () => DeckLayers | null;
  status: (text: string, kind?: "" | "ready" | "error") => void;
  fail: (what: string, e: unknown) => void;
  /** Load the pack parts these labels and types name (a no-op otherwise). */
  ensureLoaded: (names: string[]) => Promise<number>;
  /** A run wrote to the store: show its record and redraw the layers. */
  landed: (what: string, summary: RunSummary) => Promise<void>;
  /** The labels whose nodes carry geometry. */
  nodeLabels: () => string[];
  /** The features a label has on the map (empty until its layer is read). */
  features: (label: string) => GeoJSON.Feature[];
  /** The open store's network, when it is not a street network. */
  network: () => { nodeLabel: string; edgeType: string; speedMps?: number } | undefined;
}

/** Near to far: the colours of the bands and of the search front. */
const RAMP = ["#ffe066", "#ffa94d", "#ff6b6b", "#cc5de8", "#5c7cfa"];
const REACH_SOURCE = "reach";

function hex(color: string): [number, number, number] {
  const n = Number.parseInt(color.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

function el<T extends HTMLElement = HTMLElement>(id: string): T {
  return document.getElementById(id) as T;
}

type Pick = ((at: maplibregl.LngLat) => void) | null;

export class Build {
  private network: (NetworkInfo & { key: string }) | null = null;
  private pick: Pick = null;

  private origin: maplibregl.Marker | null = null;
  private reach: Reach | null = null;
  private limits: number[] = [];
  private computing = false;
  private pending: maplibregl.LngLat | null = null;
  private playing = 0;

  private ends: maplibregl.Marker[] = [];
  private path: GeoJSON.Feature | null = null;
  /** The streets closed in the network in memory, and what that did. */
  private whatIf: WhatIf | null = null;
  /** The pairs an enrichment's dry run found, drawn before anything is written. */
  private preview: GeoJSON.Feature[] = [];

  constructor(private ctx: BuildContext) {
    el("reach-drop").addEventListener("click", () => this.dropOrigin());
    el("reach-play").addEventListener("click", () => this.play());
    el("reach-clear").addEventListener("click", () => this.clearReach());
    el("reach-store").addEventListener("click", () => void this.storeReach());
    for (const id of ["reach-profile", "reach-weight", "reach-bands"]) {
      el(id).addEventListener("change", () => {
        if (id === "reach-weight") {
          el<HTMLInputElement>("reach-bands").value =
            this.weight() === "time" ? "5, 10, 15" : "400, 800, 1200";
        }
        if (this.origin) void this.compute(this.origin.getLngLat());
        if (this.ends.length === 2) void this.route();
      });
    }
    el("route-pick").addEventListener("click", () => this.pickRoute());
    el("route-clear").addEventListener("click", () => this.clearRoute());
    el("recipe-walkshed").addEventListener("click", () => this.pickWalkshed());
    el("closure-pick").addEventListener("click", () => this.pickClosure());
    el("closure-clear").addEventListener("click", () => void this.reopen());
    el("enrich-preview").addEventListener("click", () => void this.enrich(true));
    el("enrich-run").addEventListener("click", () => void this.enrich(false));
    el("enrich-predicate").addEventListener("change", () => this.syncEnrichForm());
    this.syncEnrichForm();
  }

  /** Call once the map's style has loaded: the bands' and the route's layers. */
  attach(): void {
    const { map } = this.ctx;
    map.addSource(REACH_SOURCE, {
      type: "geojson",
      data: { type: "FeatureCollection", features: [] },
    });
    const byRank = [
      "match",
      ["get", "rank"],
      ...RAMP.flatMap((color, i) => [i, color]),
      RAMP[RAMP.length - 1],
    ] as unknown as maplibregl.ExpressionSpecification;
    map.addLayer(
      {
        id: "reach-fill",
        type: "fill",
        source: REACH_SOURCE,
        filter: ["==", ["geometry-type"], "Polygon"],
        paint: { "fill-color": byRank, "fill-opacity": 0.2 },
      },
      "results-fill",
    );
    map.addLayer(
      {
        id: "reach-line",
        type: "line",
        source: REACH_SOURCE,
        filter: ["==", ["geometry-type"], "Polygon"],
        paint: { "line-color": byRank, "line-width": 1.5 },
      },
      "results-fill",
    );
    map.addLayer(
      {
        id: "reach-route",
        type: "line",
        source: REACH_SOURCE,
        filter: ["all", ["==", ["geometry-type"], "LineString"], ["!", ["has", "kind"]]],
        layout: { "line-cap": "round", "line-join": "round" },
        paint: { "line-color": "#ffffff", "line-width": 4, "line-opacity": 0.95 },
      },
      "results-fill",
    );
    // A closed street, and the pairs an enrichment would link.
    map.addLayer(
      {
        id: "reach-closed",
        type: "line",
        source: REACH_SOURCE,
        filter: ["==", ["get", "kind"], "closed"],
        layout: { "line-cap": "round" },
        paint: { "line-color": "#ff4d4f", "line-width": 6, "line-dasharray": [0.6, 1.4] },
      },
      "results-fill",
    );
    map.addLayer(
      {
        id: "reach-preview",
        type: "line",
        source: REACH_SOURCE,
        filter: ["==", ["get", "kind"], "preview"],
        paint: {
          "line-color": "#ffa94d",
          "line-width": 1.5,
          "line-opacity": 0.85,
          "line-dasharray": [2, 2],
        },
      },
      "results-fill",
    );
  }

  /** True while the tab is waiting for a click on the map. */
  wantsClick(): boolean {
    return this.pick !== null;
  }

  /** Hand the tab the map click it was waiting for. */
  click(at: maplibregl.LngLat): void {
    this.pick?.(at);
  }

  /** The store changed: nothing computed before applies any more. */
  reset(): void {
    this.network = null;
    el("route-assumptions").textContent = "";
    this.pick = null;
    this.whatIf = null;
    this.preview = [];
    this.syncClosures();
    this.clearReach();
    this.clearRoute();
    this.refreshLabels();
    el("enrich-info").textContent = "";
  }

  // --- The network ---------------------------------------------------------

  /** Which kind of network the form is set up for ("" for streets). */
  private formFor: string | null = null;

  /** The store's network changed kind: a building's own network has no
   * travel profile and is a few tens of metres across, so the form
   * starts on metres and the profile picker goes away. */
  syncNetwork(): void {
    const own = this.ctx.network();
    const kind = own ? `${own.nodeLabel}/${own.edgeType}` : "";
    if (kind === this.formFor) return;
    this.formFor = kind;
    this.network = null;
    el("route-assumptions").textContent = "";
    el("reach-profile").hidden = Boolean(own);
    el<HTMLSelectElement>("reach-weight").value = own ? "distance" : "time";
    el<HTMLInputElement>("reach-bands").value = own ? "10, 20, 30" : "5, 10, 15";
  }

  private profile(): string {
    return el<HTMLSelectElement>("reach-profile").value;
  }

  private weight(): string {
    return el<HTMLSelectElement>("reach-weight").value;
  }

  /** `geo-route`'s network flags for the open store: the street network
   * under the chosen profile, or the store's own network (a building's
   * waypoints and lanes), whose travel time is one speed, not a profile. */
  private networkOpts(): Record<string, unknown> {
    const own = this.ctx.network();
    const opts: Record<string, unknown> = { weight: this.weight() };
    if (!own) return { ...opts, profile: this.profile() };
    opts["node-label"] = own.nodeLabel;
    opts["edge-type"] = own.edgeType;
    if (this.weight() === "time") opts["speed-mps"] = String(own.speedMps ?? 1);
    return opts;
  }

  /** Read the network into memory, once per profile and weight. */
  private async ensureNetwork(): Promise<NetworkInfo> {
    const own = this.ctx.network();
    const key = `${own?.nodeLabel ?? ""}/${this.profile()}/${this.weight()}`;
    if (this.network?.key === key) return this.network;
    this.ctx.status(own ? `reading the ${own.edgeType} network…` : "reading the street network…");
    await this.ctx.ensureLoaded([own?.edgeType ?? "SEGMENT"]);
    const info = await this.ctx.client.loadNetwork(this.networkOpts());
    this.network = { ...info, key };
    const { coverage, turnRestrictions, snap } = info.diagnostics;
    el("route-assumptions").textContent =
      `Coverage ${coverage}. Turn restrictions ${turnRestrictions}. Points snap within ${snap.maxM} m ` +
      "of the largest weak component, then use the nearer end. Approach cost is excluded. " +
      "One-way arcs can block the return. Reach polygons are approximate.";
    // A network read again is the store's: its closures went with the old one.
    this.whatIf = null;
    this.syncClosures();
    this.ctx.status(
      `network in memory: ${info.nodes.toLocaleString()} junctions, ${info.arcs.toLocaleString()} arcs ` +
        (info.frame ? `in the local frame '${info.frame}' ` : "") +
        `(${own ? "" : `${info.profile} `}by ${info.weight}, read in ${Math.round(info.loadMs)} ms)`,
      "ready",
    );
    return this.network;
  }

  // --- Reach -----------------------------------------------------------------

  /** The bands as the router wants them: seconds for minutes typed,
   * metres for metres. */
  private readLimits(): number[] {
    const scale = this.weight() === "time" ? 60 : 1;
    const limits = el<HTMLInputElement>("reach-bands")
      .value.split(/[\s,]+/)
      .map(Number)
      .filter((n) => Number.isFinite(n) && n > 0)
      .map((n) => n * scale)
      .sort((a, b) => a - b);
    return [...new Set(limits)].slice(0, RAMP.length);
  }

  private dropOrigin(): void {
    this.ctx.status("click the map to drop the origin (Esc cancels)");
    setCursor(this.ctx.map, "crosshair");
    this.pick = (at) => {
      this.pick = null;
      setCursor(this.ctx.map, "");
      this.origin?.remove();
      this.origin = new maplibregl.Marker({ draggable: true, color: RAMP[0] })
        .setLngLat(at)
        .addTo(this.ctx.map);
      this.origin.on("drag", () => void this.compute(this.origin!.getLngLat()));
      void this.compute(at);
    };
  }

  /** Drop the origin at a point with these settings, compute, and play
   * the search (a tour step). */
  async reachAt(
    at: [number, number],
    opts: { bands: string; weight: "time" | "distance"; profile?: string },
  ): Promise<void> {
    el<HTMLSelectElement>("reach-weight").value = opts.weight;
    el<HTMLSelectElement>("reach-profile").value = opts.profile ?? "walk";
    el<HTMLInputElement>("reach-bands").value = opts.bands;
    this.origin?.remove();
    this.origin = new maplibregl.Marker({ draggable: true, color: RAMP[0] })
      .setLngLat(at)
      .addTo(this.ctx.map);
    this.origin.on("drag", () => void this.compute(this.origin!.getLngLat()));
    await this.compute(this.origin.getLngLat());
    if (!matchMedia("(prefers-reduced-motion: reduce)").matches) this.play();
  }

  /** Take the tab's drawings off the map. */
  clear(): void {
    this.pick = null;
    this.preview = [];
    // A what-if lasts as long as it is on screen.
    if (this.whatIf?.closed.length) void this.reopen();
    this.clearReach();
    this.clearRoute();
  }

  /** The what-if in force, as the tests read it. */
  get closures(): WhatIf | null {
    return this.whatIf;
  }

  /** How many pairs the last dry run drew. */
  get previewCount(): number {
    return this.preview.length;
  }

  /** Forget a pending pick (Esc). */
  cancelPick(): void {
    if (!this.pick) return;
    this.pick = null;
    setCursor(this.ctx.map, "");
    this.ctx.status("cancelled");
  }

  /** Compute the bands around a point; a drag that outruns the answer
   * keeps only its latest position. */
  private async compute(at: maplibregl.LngLat): Promise<void> {
    if (this.computing) {
      this.pending = at;
      return;
    }
    this.computing = true;
    try {
      const limits = this.readLimits();
      if (limits.length === 0) throw new Error("type at least one band, e.g. 5, 10, 15");
      await this.ensureNetwork();
      const started = performance.now();
      const reach = await this.ctx.client.isochrone(at.lng, at.lat, limits);
      this.reach = reach;
      this.limits = limits;
      this.drawReach(Infinity);
      const unit = this.weight() === "time" ? "min" : "m";
      const show = (l: number): string => String(this.weight() === "time" ? l / 60 : l);
      el("reach-info").textContent =
        `${reach.reached.length / 3} junctions within ${show(limits[limits.length - 1])} ${unit} ` +
        `(${this.profile()}), computed in ${(performance.now() - started).toFixed(0)} ms. ` +
        "Drag the marker.";
      for (const id of ["reach-play", "reach-clear", "reach-store"]) {
        el<HTMLButtonElement>(id).disabled = false;
      }
    } catch (e) {
      this.ctx.fail("reach", e);
    } finally {
      this.computing = false;
      const next = this.pending;
      this.pending = null;
      if (next) void this.compute(next);
    }
  }

  /** Draw the bands and the junctions reached at a cost up to `front`
   * (the bands only once the front has passed them all). */
  private drawReach(front: number): void {
    const reach = this.reach;
    const max = this.limits[this.limits.length - 1] ?? 1;
    const features: GeoJSON.Feature[] = [];
    if (reach) {
      // Widest first, so the nearer bands draw on top.
      const bands = [...reach.bands.features].reverse();
      for (const f of bands) {
        const band = Number(f.properties?.band);
        if (band > front) continue;
        features.push({
          ...f,
          properties: { ...f.properties, rank: this.limits.indexOf(band) },
        });
      }
    }
    if (this.path) {
      // The search's own list of junctions is drawn below, not stored
      // on the line.
      const { explored: _explored, ...shown } = this.path.properties ?? {};
      features.push({ ...this.path, properties: shown });
    }
    for (const c of this.whatIf?.closed ?? []) {
      features.push({
        type: "Feature",
        geometry: { type: "LineString", coordinates: c.line },
        properties: { kind: "closed", from: c.from, to: c.to },
      });
    }
    features.push(...this.preview);
    (this.ctx.map.getSource(REACH_SOURCE) as maplibregl.GeoJSONSource | undefined)?.setData({
      type: "FeatureCollection",
      features,
    });

    const deck = this.ctx.deck();
    if (!deck) return;
    this.drawSearch(deck);
    if (!reach) {
      deck.set("reach:front", null);
      return;
    }
    const dots: Array<[number, number, number]> = [];
    for (let i = 0; i < reach.reached.length; i += 3) {
      if (reach.reached[i + 2] <= front) {
        dots.push([reach.reached[i], reach.reached[i + 1], reach.reached[i + 2]]);
      }
    }
    const ramp = RAMP.map(hex);
    deck.set(
      "reach:front",
      new ScatterplotLayer<[number, number, number]>({
        id: "reach:front",
        data: dots,
        getPosition: (d) => [d[0], d[1]],
        getFillColor: (d) => {
          const rank = this.limits.findIndex((l) => d[2] <= l);
          return ramp[rank < 0 ? ramp.length - 1 : Math.min(rank, ramp.length - 1)];
        },
        radiusUnits: "pixels",
        // The front itself glows a little larger than what it has passed.
        getRadius: (d) => (Number.isFinite(front) && front - d[2] < max * 0.04 ? 4.5 : 2.4),
        updateTriggers: { getRadius: front, getFillColor: this.limits.join() },
        // @ts-expect-error `beforeId` is read by the MapLibre overlay, not typed on the layer.
        beforeId: TOP_ANCHOR,
      }),
    );
  }

  /** The junctions a route's search expanded (faint, under the route),
   * and the ones a closure cut off from the network (red). */
  private drawSearch(deck: DeckLayers): void {
    const flat = (this.path?.properties?.explored as number[] | undefined) ?? [];
    const explored: Array<[number, number]> = [];
    for (let i = 0; i + 1 < flat.length; i += 2) explored.push([flat[i], flat[i + 1]]);
    deck.set(
      "reach:explored",
      explored.length > 0
        ? new ScatterplotLayer<[number, number]>({
            id: "reach:explored",
            data: explored,
            getPosition: (d) => d,
            getFillColor: [255, 255, 255, 110],
            radiusUnits: "pixels",
            getRadius: 2.2,
            // @ts-expect-error `beforeId` is read by the MapLibre overlay, not typed on the layer.
            beforeId: TOP_ANCHOR,
          })
        : null,
    );
    const cut = this.whatIf?.cutOffAt ?? [];
    const lost: Array<[number, number]> = [];
    for (let i = 0; i + 1 < cut.length; i += 2) lost.push([cut[i], cut[i + 1]]);
    deck.set(
      "reach:cutoff",
      lost.length > 0
        ? new ScatterplotLayer<[number, number]>({
            id: "reach:cutoff",
            data: lost,
            getPosition: (d) => d,
            getFillColor: [255, 77, 79, 235],
            getLineColor: [13, 17, 23, 255],
            stroked: true,
            lineWidthMinPixels: 1,
            radiusUnits: "pixels",
            getRadius: 5,
            // @ts-expect-error `beforeId` is read by the MapLibre overlay, not typed on the layer.
            beforeId: TOP_ANCHOR,
          })
        : null,
    );
  }

  /** Play the search: the front spreads from the origin to the last band. */
  private play(): void {
    if (!this.reach) return;
    cancelAnimationFrame(this.playing);
    const max = this.limits[this.limits.length - 1];
    const started = performance.now();
    const frame = (now: number): void => {
      const t = (now - started) / 3500;
      this.drawReach(t >= 1 ? Infinity : max * t);
      if (t < 1) this.playing = requestAnimationFrame(frame);
    };
    this.playing = requestAnimationFrame(frame);
  }

  private clearReach(): void {
    cancelAnimationFrame(this.playing);
    this.origin?.remove();
    this.origin = null;
    this.reach = null;
    this.drawReach(Infinity);
    el("reach-info").textContent = "";
    for (const id of ["reach-play", "reach-clear", "reach-store"]) {
      el<HTMLButtonElement>(id).disabled = true;
    }
  }

  /** Write the bands on screen to the store: `geo-route --mode isochrone`
   * from the same origin, with `--reachable`. */
  private async storeReach(): Promise<void> {
    if (!this.origin) return;
    const at = this.origin.getLngLat();
    this.ctx.status("storing the bands…");
    try {
      const summary = await this.ctx.client.route({
        mode: "isochrone",
        // A position on the map; the worker gives a network in a local
        // frame the frame's own metres.
        origin: `${at.lng.toFixed(9)},${at.lat.toFixed(9)}`,
        bands: this.limits.map(String),
        ...this.networkOpts(),
        reachable: true,
      });
      await this.ctx.landed("the bands", summary);
    } catch (e) {
      this.ctx.fail("storing the bands", e);
    }
  }

  // --- Route -----------------------------------------------------------------

  private pickRoute(): void {
    this.clearRoute();
    this.ctx.status("click the start, then the end (Esc cancels)");
    setCursor(this.ctx.map, "crosshair");
    this.pick = (at) => {
      const marker = new maplibregl.Marker({
        draggable: true,
        color: this.ends.length === 0 ? "#69db7c" : "#ff6b6b",
      })
        .setLngLat(at)
        .addTo(this.ctx.map);
      marker.on("dragend", () => void this.route());
      this.ends.push(marker);
      if (this.ends.length < 2) return;
      this.pick = null;
      setCursor(this.ctx.map, "");
      void this.route();
    };
  }

  /** Put the two ends at these points and route between them; with
   * `close`, first close the street nearest that point (a tour step). */
  async routeBetween(
    from: [number, number],
    to: [number, number],
    close?: [number, number],
  ): Promise<void> {
    this.clearRoute();
    for (const [at, color] of [
      [from, "#69db7c"],
      [to, "#ff6b6b"],
    ] as const) {
      const marker = new maplibregl.Marker({ draggable: true, color })
        .setLngLat(at)
        .addTo(this.ctx.map);
      marker.on("dragend", () => void this.route());
      this.ends.push(marker);
    }
    if (this.whatIf?.closed.length) await this.reopen();
    if (close) await this.closeAt(close);
    else await this.route();
  }

  /** The route on screen, as the tests read it. */
  get routed(): GeoJSON.Feature | null {
    return this.path;
  }

  private async route(): Promise<void> {
    if (this.ends.length < 2) return;
    try {
      await this.ensureNetwork();
      const [a, b] = this.ends.map((m) => m.getLngLat());
      const started = performance.now();
      this.path = await this.ctx.client.path([a.lng, a.lat], [b.lng, b.lat]);
      this.drawReach(Infinity);
      el<HTMLButtonElement>("route-clear").disabled = false;
      if (!this.path) {
        el("route-info").textContent = "the end cannot be reached from the start";
        return;
      }
      const p = this.path.properties as Record<string, number | string>;
      const searched =
        typeof p.exploredCount === "number"
          ? ` The search (${p.search === "astar" ? "A*" : "Dijkstra"}) expanded ` +
            `${Number(p.exploredCount).toLocaleString()} of ` +
            `${Number(p.networkJunctions).toLocaleString()} junctions: the dots.`
          : "";
      const cost =
        p.unit === "s"
          ? `${(Number(p.cost) / 60).toFixed(1)} min`
          : `${Math.round(Number(p.cost)).toLocaleString()} ${p.unit}`;
      el("route-info").textContent =
        `${cost} ${p.profile} by ${p.weight}: ${Math.round(Number(p.lengthM)).toLocaleString()} m ` +
        `through ${p.junctions} junctions, found in ${(performance.now() - started).toFixed(0)} ms. ` +
        `Drag either end.${searched}`;
    } catch (e) {
      this.ctx.fail("route", e);
    }
  }

  private clearRoute(): void {
    for (const m of this.ends) m.remove();
    this.ends = [];
    this.path = null;
    this.drawReach(Infinity);
    el("route-info").textContent = "";
    el<HTMLButtonElement>("route-clear").disabled = true;
  }

  // --- Recipes: a recorded sequence of package runs, as one click -----------------

  private pickWalkshed(): void {
    this.ctx.status("click the map where the walk starts (Esc cancels)");
    setCursor(this.ctx.map, "crosshair");
    this.pick = (at) => {
      this.pick = null;
      setCursor(this.ctx.map, "");
      void this.walkshed([at.lng, at.lat]);
    };
  }

  /** `docs/recipes/walkshed.md` on the open store: reachability bands
   * around a point (`geo-route --mode isochrone --reachable`), then
   * every feature label joined to them (`geo-enrich --predicate within
   * --type IN_WALKSHED`), then the score. Each run's record is listed as
   * it lands. Returns the score's rows. */
  async walkshed(
    at: [number, number],
    minutes: number[] = [10, 15],
  ): Promise<Array<Record<string, unknown>>> {
    const log = el("recipe-log");
    log.textContent = "";
    const note = (text: string, failed = false): void => {
      const li = document.createElement("li");
      li.textContent = text;
      if (failed) li.className = "failed";
      log.appendChild(li);
    };
    const own = this.ctx.network();
    try {
      await this.ctx.ensureLoaded([own?.edgeType ?? "SEGMENT"]);
      const bands = minutes.map((m) => String(m * 60));
      const route = await this.ctx.client.route({
        mode: "isochrone",
        origin: `${at[0].toFixed(9)},${at[1].toFixed(9)}`,
        bands,
        reachable: true,
        ...(own
          ? {
              "node-label": own.nodeLabel,
              "edge-type": own.edgeType,
              weight: "time",
              "speed-mps": String(own.speedMps ?? 1),
            }
          : { weight: "time", profile: "walk" }),
      });
      note(`geo-route: ${route.message ?? route.status}`);
      await this.ctx.landed("the walk-shed", route);
      // Everything with a geometry of its own, bar the network and the
      // bands themselves.
      const skip = new Set([
        "Isochrone",
        "RoutePath",
        "H3Cell",
        "Junction",
        "Connector",
        own?.nodeLabel ?? "",
      ]);
      for (const label of this.ctx.nodeLabels().filter((l) => !skip.has(l))) {
        try {
          await this.ctx.ensureLoaded([label]);
          const run = await this.ctx.client.enrich({
            from: label,
            to: "Isochrone",
            predicate: "within",
            type: "IN_WALKSHED",
          });
          note(`geo-enrich: ${run.message ?? run.status}`);
        } catch (e) {
          // A label that carries only a `loc` has no geometry to test.
          note(`geo-enrich ${label}: ${e instanceof Error ? e.message : String(e)}`, true);
        }
      }
      const score = await this.ctx.client.rows(WALKSHED_SCORE);
      const words = score.map(
        (r) => `${Number(r.n).toLocaleString()} ${r.label} in ${Number(r.band) / 60} min`,
      );
      note(words.length > 0 ? `score: ${words.join(" · ")}` : "score: nothing is inside the bands");
      this.ctx.status("walk-shed recipe: done", "ready");
      return score;
    } catch (e) {
      note(e instanceof Error ? e.message : String(e), true);
      this.ctx.fail("the walk-shed recipe", e);
      return [];
    }
  }

  // --- What if: a street closed in the network in memory -------------------------

  private pickClosure(): void {
    this.ctx.status("click a street to close it (Esc cancels)");
    setCursor(this.ctx.map, "crosshair");
    this.pick = (at) => {
      this.pick = null;
      setCursor(this.ctx.map, "");
      void this.closeAt([at.lng, at.lat]);
    };
  }

  /** Close the street nearest a point and recompute what is on screen
   * (the tests and a tour step call this directly). */
  async closeAt(at: [number, number]): Promise<WhatIf | null> {
    try {
      await this.ensureNetwork();
      this.whatIf = await this.ctx.client.closeStreet(at[0], at[1]);
      this.syncClosures();
      await this.recompute();
      return this.whatIf;
    } catch (e) {
      this.ctx.fail("closing a street", e);
      return null;
    }
  }

  private async reopen(): Promise<void> {
    try {
      this.whatIf = await this.ctx.client.reopenStreets();
      this.syncClosures();
      await this.recompute();
    } catch (e) {
      this.ctx.fail("reopening", e);
    }
  }

  /** The reach and the route again, on the network as it now is. */
  private async recompute(): Promise<void> {
    if (this.origin) await this.compute(this.origin.getLngLat());
    if (this.ends.length === 2) await this.route();
    this.drawReach(Infinity);
  }

  /** The what-if's words and its button. */
  private syncClosures(): void {
    const w = this.whatIf;
    const n = w?.closed.length ?? 0;
    el<HTMLButtonElement>("closure-clear").disabled = n === 0;
    if (!w || n === 0) {
      el("closure-info").textContent = "";
      return;
    }
    const parts = w.components - w.componentsBefore;
    el("closure-info").textContent =
      `${n} street${n === 1 ? "" : "s"} closed. ` +
      (w.cutOff > 0
        ? `${w.cutOff.toLocaleString()} junction${w.cutOff === 1 ? " is" : "s are"} cut off from ` +
          `the network (red), in ${parts} new piece${parts === 1 ? "" : "s"}.`
        : "Nothing is cut off: there is another way round.");
  }

  // --- Relate (geo-enrich) -------------------------------------------------------

  /** Lines between the first pairs a dry run found, where both ends are
   * on the map. */
  private previewOf(summary: RunSummary, from: string, to: string): GeoJSON.Feature[] {
    const pairs = (summary.details?.samplePairs as Array<[string, string]> | undefined) ?? [];
    const index = (label: string): Map<string, [number, number]> => {
      const out = new Map<string, [number, number]>();
      for (const f of this.ctx.features(label)) {
        const at = f.geometry ? anchor(f.geometry) : null;
        if (at && typeof f.properties?.key === "string") out.set(f.properties.key, at);
      }
      return out;
    };
    const [a, b] = [index(from), from === to ? null : index(to)];
    const lines: GeoJSON.Feature[] = [];
    for (const [x, y] of pairs) {
      const [p, q] = [a.get(x), (b ?? a).get(y)];
      if (p && q) {
        lines.push({
          type: "Feature",
          geometry: { type: "LineString", coordinates: [p, q] },
          properties: { kind: "preview", from: x, to: y },
        });
      }
    }
    return lines;
  }

  /** Refill the label pickers from what the store can draw. */
  refreshLabels(): void {
    const labels = this.ctx.nodeLabels();
    for (const id of ["enrich-from", "enrich-to"]) {
      const select = el<HTMLSelectElement>(id);
      const was = select.value;
      select.textContent = "";
      for (const label of labels) {
        const option = document.createElement("option");
        option.value = label;
        option.textContent = label;
        select.appendChild(option);
      }
      if (labels.includes(was)) select.value = was;
      else if (id === "enrich-to" && labels.length > 1) select.value = labels[1];
    }
  }

  private predicate(): string {
    return el<HTMLSelectElement>("enrich-predicate").value;
  }

  /** Which of the form's fields the predicate uses. */
  private syncEnrichForm(): void {
    const p = this.predicate();
    const param = el<HTMLInputElement>("enrich-param");
    const hint: Record<string, string> = {
      dwithin: "metres",
      knn: "k nearest",
      h3: "H3 resolution (0–15)",
    };
    param.hidden = !(p in hint);
    param.placeholder = hint[p] ?? "";
    if (p === "dwithin" && !param.value) param.value = "100";
    if (p === "knn" && !param.value) param.value = "3";
    if (p === "h3" && !param.value) param.value = "9";
    // A lattice or a mesh is built over one label.
    el("enrich-to").hidden = ["h3", "delaunay", "voronoi"].includes(p);
  }

  private async enrich(dryRun: boolean): Promise<void> {
    const from = el<HTMLSelectElement>("enrich-from").value;
    const to = el<HTMLSelectElement>("enrich-to").value;
    const p = this.predicate();
    if (!from) {
      this.ctx.status("there is no label to relate yet: import something first", "error");
      return;
    }
    const opts: Record<string, unknown> = { from, predicate: p };
    const oneLabel = ["h3", "delaunay", "voronoi"].includes(p);
    if (!oneLabel) opts.to = to;
    const n = Number(el<HTMLInputElement>("enrich-param").value);
    if (p === "dwithin") opts["distance-m"] = n;
    if (p === "knn") opts.k = n;
    if (p === "h3") opts.res = n;
    if (dryRun) opts["dry-run"] = true;
    const info = el("enrich-info");
    info.textContent = dryRun ? "counting…" : "writing…";
    try {
      await this.ctx.ensureLoaded(oneLabel ? [from] : [from, to]);
      const summary = await this.ctx.client.enrich(opts);
      info.textContent = String(summary.message ?? summary.status);
      if (dryRun) {
        const frame = summary.details?.frame;
        info.textContent += frame
          ? ` · ${frame} x, y in metres`
          : " · WGS 84 longitude, latitude in degrees";
      }
      // What a dry run found is drawn; what a real run wrote is a layer.
      this.preview = dryRun ? this.previewOf(summary, from, oneLabel ? from : to) : [];
      this.drawReach(Infinity);
      if (dryRun) {
        if (this.preview.length > 0) {
          info.textContent += ` — the first ${this.preview.length} drawn (dashed).`;
        }
        this.ctx.status(`dry run: ${summary.message ?? summary.status}`, "ready");
      } else await this.ctx.landed(`${p} relationships`, summary);
    } catch (e) {
      info.textContent = "";
      this.ctx.fail("relate", e);
    }
  }
}
