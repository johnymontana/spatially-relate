import type { RoutePoint } from "../../../browser/index.js";
import type { Experiment, Scene } from "./fieldwork.worker";

type Result<K extends Scene> = Extract<Experiment, { kind: K }>;
const scenes = {
  roadside: {
    question: "Which buildings lie within 100 metres?",
    options: ["Footprints", "Points"], notebook: "21-roadside-buildings",
  },
  detour: {
    question: "Can the crew drive home?",
    options: ["Reset · open", "Close a–b", "GPS track"], notebook: "22-route-rehearsal",
  },
  sightline: {
    question: "When can the driver see the sign?",
    options: ["Screen up", "Screen removed"], notebook: "23-reading-a-crossing",
  },
};
const root = document.querySelector<HTMLElement>("#fieldwork")!;
const find = <T extends Element = HTMLElement>(selector: string) => root.querySelector<T>(selector)!;
const diagram = find<SVGSVGElement>("svg");
const options = find(".fw-options");
const tabs = root.querySelectorAll<HTMLButtonElement>(".fw-tabs button");
const cache = new Map<Scene, Experiment>();
const ink = "#153449", teal = "#087669", rust = "#b54b1e", muted = "#596f7b";

function label(x: number, y: number, text: string, color = ink) {
  return `<text x="${x}" y="${y}" fill="${color}" text-anchor="middle">${text}</text>`;
}
function dot(x: number, y: number, color = ink, r = 6) {
  return `<circle cx="${x}" cy="${y}" r="${r}" fill="${color}" stroke="white" stroke-width="2"/>`;
}
function path<T>(points: readonly T[], project: (point: T) => number[]) {
  return "M" + points.map(project).join("L");
}

function roadside(data: Result<"roadside">, mode: number) {
  const { centres, roads, walls, points, corridor, radius, uploadBytes } = data;
  const hits = mode ? points : walls;
  // Rotate the local map so the north end of the long building fits to the right.
  const scale = 1.1, origin = 150;
  const xy = ([lon, lat]: RoutePoint): [number, number] =>
    [origin + (lat - 45.52) * 111140 * scale, 170 + (lon + 122.68) * 78130 * scale];
  const area = mode
    ? ["east", "west"].map(k => {
        const [cx, cy] = xy(centres[k]);
        return `<circle cx="${cx}" cy="${cy}" r="${radius * scale}"/>`;
      }).join("")
    : `<path d="${corridor.coordinates.flat().map(ring => path(ring, xy) + "Z").join("")}" fill-rule="evenodd"/>`;
  let svg = `<g fill="#b9e6df" stroke="#63ada7" opacity=".75">${area}</g>`;
  for (const road of roads) svg += `<path d="${path(road, xy)}" stroke="${ink}" stroke-width="8"/>`;
  // The footprint page contains both buildings, even when just one point qualifies.
  walls.keys.forEach((key, i) => {
    const color = hits.keys.includes(key) ? key === "long" ? rust : teal : muted;
    let outline = "";
    for (let r = walls.partOffsets[walls.featureOffsets[i]]; r < walls.partOffsets[walls.featureOffsets[i + 1]]; r++) {
      const ring: RoutePoint[] = [];
      for (let j = walls.ringOffsets[r]; j < walls.ringOffsets[r + 1]; j++) {
        ring.push([walls.coordinates[2 * j], walls.coordinates[2 * j + 1]]);
      }
      outline += path(ring, xy) + "Z";
    }
    svg += `<path d="${outline}" fill="${color}" fill-opacity="${hits.keys.includes(key) ? .85 : .16}"
      stroke="${color}" stroke-width="2" fill-rule="evenodd"/>`;
    if (mode) svg += dot(...xy(centres[key]), color);
  });
  if (mode) for (const key of ["west", "east"]) svg += dot(...xy(centres[key]));
  const wallDistance = Math.min(...Array.from(walls.distanceM!, (m, i) =>
    walls.keys[walls.targets![i]] === "long" ? m : Infinity));
  const [x, y] = xy(centres.long);
  const end = mode ? x : origin + wallDistance * scale;
  const distance = mode ? Math.hypot(x - origin, y - xy(centres.west)[1]) / scale : wallDistance;
  svg += `<path d="M${origin} 99v-9H${end}v9" fill="none" stroke="${ink}" stroke-width="2"/>
    <path d="M72 189l34 -19M445 36h75l-10 -6m10 6l-10 6" fill="none" stroke="${ink}" stroke-width="2"/>
    ${label((origin + end) / 2, 79, Math.round(distance) + " m")}
    ${label(428, 42, "N")}${label(390, 119, "Long building", mode ? muted : rust)}
    ${label(55, 207, "Shared", teal)}${label(origin, 248, "Road")}
    ${label(333, 307, "100 m search area", teal)}
    <rect x="212" y="294" width="23" height="14" rx="3" fill="#b9e6df" stroke="#63ada7"/>`;
  return {
    svg, result: `${hits.keys.length} ${hits.keys.length === 1 ? "building" : "buildings"} · ${hits.targets!.length} links`,
    insight: mode
      ? "The long building drops off the list. Its representative point sits outside both search circles."
      : "Both sections reach the long building’s nearest wall. The inspection list counts each building once.",
    caption: `Third building off map · ${uploadBytes.toLocaleString("en-US")} bytes planned`,
  };
}

function detour(data: Result<"detour">, mode: number) {
  const [direct, via] = data.routes;
  const closed = mode === 1, tracking = mode === 2;
  type Vertex = readonly [number, number, number?];
  const xy = ([x, y]: Vertex): [number, number] => [70 + .42 * x, 253 - .42 * y];
  function line(coords: readonly Vertex[], color: string, width: number) {
    return `<path d="${path(coords, xy)}" fill="none" stroke-linecap="round" stroke-linejoin="round"
      stroke="${color}" stroke-width="${width}"/>`;
  }
  const branch = via.geometry, main = direct.geometry;
  if (branch.type !== "LineString" || main.type !== "LineString") throw Error("Missing route geometry");
  let svg = line(branch.coordinates, tracking ? "#b3c4ca" : rust, 9)
    + line(main.coordinates, closed || tracking ? "#b3c4ca" : teal, 9);
  for (const [i, p] of branch.coordinates.entries()) {
    const [x, y] = xy(p);
    svg += dot(x, y, ink, 19) + label(x, y + 6, ["a", "c", "b"][i], "white");
  }
  if (tracking) {
    const part = data.match.parts[0];
    for (const interval of part.intervals) {
      if (interval.geometry.type === "LineString") svg += line(interval.geometry.coordinates, teal, 10);
    }
    for (const sample of part.samples) svg += dot(...xy(sample.at), teal, 7);
    svg += label(280, 169, "Gap in the recording", rust)
      + label(280, 298, `Jump limit · ${data.maxJumpM} m`)
      + `<path d="M154 240v-38H406v38" stroke="${rust}" fill="none" stroke-dasharray="6 4" stroke-width="2"/>`;
  } else {
    svg += `<path d="M166 139l25 -5 -5 25zM387 136l5 25 -25 -5z" stroke="white" fill="${ink}" stroke-width="2"/>`
      + label(280, 165, "One way", rust) + label(280, 192, via.lengthM.toLocaleString("en-US") + " m", rust);
    svg += closed ? `<path d="M266 239l28 28m0 -28l-28 28" stroke="${rust}" stroke-width="7"/>`
      + label(280, 301, "Road closed", rust)
      : label(280, 301, "Two ways · " + direct.lengthM.toLocaleString("en-US") + " m", teal)
        + `<path d="M214 241l-22 12 22 12zM346 241l22 12 -22 12z" stroke="white" fill="${ink}" stroke-width="2"/>`;
  }
  return {
    svg, result: tracking ? `${Math.round(data.match.lengthM)} m matched`
      : closed ? `+${data.outbound.lengthM - direct.lengthM} m outbound` : `${data.routes.length} routes to b`,
    insight: tracking ? "A 600 m jump splits four fixes into two short stretches. The matcher leaves the gap open."
      : closed ? `Both inspections (${data.keys.join(", ")}) remain reachable via c in ${data.outbound.lengthM} m. `
        + `${data.closure} leaves no driving route back on leg ${data.back.leg} (b → a). Zero round trips.`
      : `Nearby and reachable from a via staging point b · ${data.keys.join(", ")}. `
        + `Both inspections allow a ${data.reset.lengthM} m round trip. Only the direct road brings the crew home.`,
    caption: tracking ? "Before the closure · Matched intervals in teal"
      : `${data.pack} · Building import ${data.sourceRun} · Footprint join ${data.joinRun}`,
  };
}

function sightline(data: Result<"sightline">, mode: number) {
  const rows = mode ? data.clear : data.screened;
  const start = rows.find(row => row.state === "visible")!.stationM;
  const missing = rows.filter(row => row.state === "unknown").length;
  const colors = { blocked: rust, visible: teal, unknown: "#ffd779", outOfView: "#97abb5" };
  const marks = { blocked: "×", visible: "●", unknown: "?", outOfView: "–" };
  const x = (m: number) => 40 + m * 8;
  const bed = Array.from(data.terrain, (z, i) => [x(i), 285 - z * 15] as const);
  const svg = `<path d="${path(bed, p => [...p])}L520 237H40Z" fill="#d2e5db" stroke="#74a891"/>
    <path d="M247 207h66l-10 17h-46Z" fill="#459abb"/>
    <path d="M40 134H520" stroke="${ink}" stroke-width="8"/>
    <path d="M208 136v35m144 -35v35M472 133v-41" stroke="${ink}" stroke-width="4"/>
    <rect x="447" y="71" width="50" height="33" rx="5" fill="${teal}"/>
    <path d="M457 88h29l-9 -9m9 9l-9 9" stroke="white" stroke-width="3" fill="none"/>
    ${mode ? "" : `<rect x="384" y="89" width="16" height="42" fill="${rust}"/>${label(392, 76, "Screen", rust)}`}
    ${label(280, 110, "Bridge deck")}${label(280, 197, "Creek")}${label(469, 58, "Sign")}
    ${label(120, 53, "Ground profile", muted)}
    ${rows.map(row => `<rect x="${x(row.stationM) - 7}" y="256" width="14" height="21" rx="2" fill="${colors[row.state]}"/>
      <text class="station" x="${x(row.stationM)}" y="272" text-anchor="middle"
            fill="${row.state === "unknown" || row.state === "outOfView" ? "#091722" : "white"}">${marks[row.state]}</text>`).join("")}
    ${[0, 20, 40, 60].map(m => label(x(m), 303, m + " m")).join("")}`;
  return {
    svg, result: `First visible at ${start} m`,
    insight: (mode ? "Removing the screen opens the view earlier."
      : "At 2 m steps, the last blocked view is at 34 m. The sign is visible from 36 to 48 m.")
      + ` A missing terrain pixel leaves ${missing} positions uncertain between 12 and 20 m.`,
    caption: `Synthetic bridge · ● visible · ${mode ? "" : "× blocked · "}? unknown · – outside view`,
  };
}

function prepareVisit() {
  const button = document.createElement("button");
  button.textContent = "Prepare visit CSV";
  button.type = "button";
  button.className = "fw-export";
  const links = find(".fw-links");
  links.append(button);
  button.onclick = () => {
    button.disabled = true;
    button.textContent = "Checking visit…";
    const pending = new Worker(new URL("./fieldwork.worker.ts", import.meta.url), { type: "module" });
    worker = pending;
    function finish(result: { csv: string } | { error: string }) {
      if (worker !== pending) return;
      pending.terminate();
      worker = undefined;
      if ("error" in result) {
        button.textContent = "Retry visit CSV";
        button.disabled = false;
        button.title = result.error;
        return;
      }
      const download = document.createElement("a");
      download.className = "fw-export";
      download.href = "data:text/csv;charset=utf-8," + encodeURIComponent(result.csv);
      download.download = "valley-V1.csv";
      download.textContent = "Download visit CSV";
      button.replaceWith(download);
    }
    pending.onmessage = event => finish(event.data);
    pending.onerror = event => finish({ error: event.message });
    pending.postMessage({ scene: "visit", base: new URL("./samples/", document.baseURI).href });
  };
}

// A single live text mutation keeps the headline and explanation together.
// Let the button state settle first and discard any superseded message.
let announcement: number | undefined;
function announce(message: string) {
  clearTimeout(announcement);
  announcement = window.setTimeout(() => {
    find(".fw-announcement").textContent = message;
  }, 200);
}

function display(data: Experiment, mode: number) {
  const view = data.kind === "roadside" ? roadside(data, mode)
    : data.kind === "detour" ? detour(data, mode) : sightline(data, mode);
  // Only numeric coordinates and our own labels go into SVG markup.
  diagram.innerHTML = view.svg;
  diagram.setAttribute("aria-label", (data.kind === "sightline" ? "Synthetic crossing. " : "") + view.result + ". " + view.insight);
  find(".fw-caption").textContent = view.caption;
  find(".fw-result").textContent = view.result;
  find(".fw-insight").textContent = view.insight;
  [...options.children].forEach((option, i) => option.ariaPressed = String(i === mode));
  announce(view.result + ". " + view.insight);
}

let worker: Worker | undefined;
function show(scene: Scene) {
  worker?.terminate();
  worker = undefined;
  const { question, notebook } = scenes[scene];
  for (const tab of tabs) tab.ariaPressed = String(tab.id === scene);
  find(".fw-question").textContent = question;
  const [python, js] = root.querySelectorAll<HTMLAnchorElement>(".fw-links a");
  python.href = "notebooks/" + notebook + ".html";
  python.textContent = "Notebook " + notebook.slice(0, 2);
  js.href = "javascript-fieldwork.html#" + scene;

  root.querySelector(".fw-export")?.remove();
  options.replaceChildren();
  diagram.replaceChildren();
  diagram.setAttribute("aria-label", question);
  find(".fw-result").textContent = find(".fw-caption").textContent = "";
  find(".fw-insight").textContent = "Running locally…";
  announce("Running locally…");
  function ready(data: Experiment) {
    scenes[scene].options.forEach((text, mode) => {
      const button = document.createElement("button");
      button.textContent = text;
      button.onclick = () => display(data, mode);
      options.append(button);
    });
    display(data, 0);
    if (scene === "sightline") prepareVisit();
  }
  function finish(message: Experiment | { error: string }) {
    if (worker !== active) return;
    active.terminate();
    worker = undefined;
    if ("error" in message) {
      const failure = "Unable to run the example. " + message.error;
      find(".fw-insight").textContent = failure;
      announce(failure);
      const retry = document.createElement("button");
      retry.textContent = "Try again";
      retry.onclick = () => show(scene);
      options.append(retry);
      return;
    }
    cache.set(scene, message);
    ready(message);
  }
  const previous = cache.get(scene);
  if (previous) return ready(previous);
  const active = new Worker(new URL("./fieldwork.worker.ts", import.meta.url), { type: "module" });
  worker = active;
  active.onmessage = event => finish(event.data);
  active.onerror = event => finish({ error: event.message });
  active.postMessage({ scene, base: new URL("./samples/", document.baseURI).href });
}

function fromHash() {
  const id = location.hash.slice(1);
  if (Object.hasOwn(scenes, id)) show(id as Scene);
  else if (!id || !options.childElementCount) show("sightline");
}
for (const tab of tabs) tab.onclick = () => {
  const hash = "#" + tab.id;
  if (location.hash !== hash) history.pushState(null, "", hash);
  show(tab.id as Scene);
};
window.addEventListener("hashchange", fromHash);
fromHash();
