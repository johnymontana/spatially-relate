/** Audit information belongs to a particular Portland pack and network. */
import type { PackManifest } from "./store/pack";

type Position = [number, number];
interface Difference {
  key: string;
  point: boolean;
  footprint: boolean;
  loc: Position;
  hypotheticalDoor: Position | null;
}

export interface Walkshed {
  network: string;
  run: string;
  origin: Position;
  originKey: string;
  reachable: boolean;
  band: number;
  key: string;
  stored: number;
  footprints: number;
  points: number;
  differences: Difference[];
}

export function reachState(manifest: PackManifest, loaded: Set<string>) {
  const parts = manifest.parts.filter(p => p.type === "REACHABLE" && p.to === "Isochrone");
  if (!parts.length) return manifest.walkshed?.reachable ? "empty" : "absent";
  if (parts.some(p => p.count > 0 && !loaded.has(p.id))) return "unloaded";
  return parts.some(p => p.count > 0) ? "ready" : "empty";
}

function add<K extends keyof HTMLElementTagNameMap>(parent: HTMLElement, tag: K, text = "") {
  const child = document.createElement(tag);
  child.textContent = text;
  parent.append(child);
  return child;
}

const n = (x: number) => x.toLocaleString("en-US");

export function drawBands(
  panel: HTMLElement, manifest: PackManifest, loaded: Set<string>, rows?: Record<string, unknown>[],
): void {
  panel.replaceChildren();
  const state = reachState(manifest, loaded);
  if (state === "absent") {
    add(panel, "span", "No junction links were packaged. ");
    const link = add(panel, "a", "Build with --reachable");
    link.href = "https://github.com/johnymontana/spatially-relate/tree/main/extensions/geo-route#isochrones-for-many-origins";
    return;
  }
  if (state === "unloaded") {
    add(panel, "span", "Junction links are in the pack and have not loaded yet.");
    return;
  }
  if (state === "ready" && !rows) {
    add(panel, "span", "Counting distinct junction keys…");
    return;
  }
  if (state === "empty" || !rows?.length) {
    add(panel, "span", "No junctions recorded in these walking bands.");
    return;
  }
  const audit = manifest.walkshed;
  const origins = new Set(rows.map(r => r.origin));
  for (const origin of origins) {
    const bands = rows.filter(r => r.origin === origin);
    const max = Math.max(1, ...bands.map(r => Number(r.reachedBy)));
    const table = add(panel, "table");
    add(table, "caption", audit && audit.originKey === origin ?
      "Pioneer Square · walk · Overture " + audit.network : "Walk from " + String(origin));
    const header = add(table, "tr");
    for (const title of ["Band", "New", "Total"]) add(header, "th", title).scope = "col";
    for (const band of bands) {
      const row = add(table, "tr");
      add(row, "th", String(band.seconds) + " s").scope = "row";
      for (const field of ["assignedHere", "reachedBy"]) {
        const value = Number(band[field]);
        const cell = add(row, "td", n(value));
        const bar = add(cell, "span");
        bar.setAttribute("aria-hidden", "true");
        bar.style.width = (100 * value / max) + "%";
      }
    }
  }
}

interface Actions {
  draw: (features: GeoJSON.Feature[], focus: boolean) => void;
  route: (from: Position, to: Position) => Promise<number | undefined>;
  clearRoute: () => void;
  active: () => boolean;
}

export function compareBuildings(
  panel: HTMLElement, audit: Walkshed | undefined, rows: Record<string, unknown>[],
  features: GeoJSON.Feature[], actions: Actions,
): void {
  panel.replaceChildren();
  if (!audit) {
    add(panel, "span", "Rebuild the Portland pack to compare footprint and point membership.");
    return;
  }
  const stored = rows.find(r => r.origin === audit.originKey)?.footprints;
  const index = new Map(features.map(f => [f.properties?.key, f]));
  if (stored !== audit.stored || audit.differences.some(d => !index.has(d.key))) {
    add(panel, "span", "The loaded layers differ from the checked pack. Reload the original Portland store.");
    return;
  }
  add(panel, "p", audit.band + " s · " + n(audit.footprints) + " footprints · " + n(audit.points) +
    " points · " + n(audit.differences.length) + " different keys. All " + n(audit.stored) +
    " stored links matched the footprint check at build time.");
  if (!audit.differences.length) return;
  const picker = add(panel, "select");
  picker.setAttribute("aria-label", "Inspect a borderline building");
  add(picker, "option", "All differing buildings").value = "";
  for (const d of audit.differences) add(picker, "option", d.key).value = d.key;
  const mode = add(panel, "select");
  mode.setAttribute("aria-label", "Building geometry");
  add(mode, "option", "Show footprints").value = "footprint";
  add(mode, "option", "Show representative points").value = "point";
  const detail = add(panel, "p");
  const route = add(panel, "button", "Route to an example door");
  route.type = "button";
  const outcome = add(panel, "p");
  outcome.setAttribute("aria-live", "polite");
  const selected = () => audit.differences.find(d => d.key === picker.value);
  const paint = () => {
    if (!actions.active()) return;
    actions.clearRoute();
    outcome.textContent = "";
    const one = selected();
    const show = one ? [one] : audit.differences;
    detail.textContent = one
      ? (one.point ? "Point inside" : "Point outside") + " · " +
        (one.footprint ? "footprint within" : "footprint extends outside") + "."
      : "Select a key to inspect the same building in both views.";
    route.hidden = !one?.hypotheticalDoor;
    if (one?.hypotheticalDoor) {
      detail.append(" No entrance is recorded. Try a hypothetical door on the wall beyond the hull.");
    }
    actions.draw(show.map(d => mode.value === "footprint" ? index.get(d.key)! : {
      type: "Feature", geometry: { type: "Point", coordinates: d.loc }, properties: { key: d.key },
    }), Boolean(one));
  };
  picker.onchange = mode.onchange = paint;
  route.onclick = async () => {
    const door = selected()?.hypotheticalDoor;
    if (!door || !actions.active()) return;
    picker.disabled = mode.disabled = route.disabled = true;
    outcome.textContent = "Routing on the walking network…";
    try {
      const seconds = await actions.route(audit.origin, door);
      outcome.textContent = seconds === undefined ? "No network route found." :
        Math.round(seconds) + " seconds to the snapped network endpoint. The last link to this hypothetical " +
        "door is unverified. Check gates, crossings, stairs and step-free access on site.";
    } catch {
      outcome.textContent = "Network unavailable. Check that the street layer loaded.";
    } finally {
      picker.disabled = mode.disabled = route.disabled = false;
    }
  };
  paint();
}
