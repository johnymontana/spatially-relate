/** A pack's source selection, published snapshot and local graph are
 * separate populations. Only the last one answers a console query. */
import type { PackManifest, PackPart } from "./pack";
import { coverageNotice } from "./timetable";

const number = (n: number) => n.toLocaleString("en-US");
const size = (bytes: number) => bytes < 100000 ? number(bytes) + " B" : (bytes / 1e6).toFixed(1) + " MB";
const sum = (parts: PackPart[]) => parts.reduce((total, p) => total + p.bytes, 0);

export function packFingerprint(m: PackManifest): string {
  return m.revision ?? [m.format, m.nodes, m.relationships, m.bytes].join(":");
}

export class Coverage {
  readonly loaded = new Set<string>();
  readonly failed = new Set<string>();
  readonly loading = new Set<string>();
  required = new Set<string>();
  nodes = 0;
  relationships = 0;
  modified = false;

  constructor(readonly pack: PackManifest) {}

  get rest() {
    return this.pack.parts.filter(p => !this.loaded.has(p.id));
  }

  get scope() {
    const m = this.pack;
    const state = this.modified ? "Locally edited graph" : this.failed.size ? "Incomplete load" :
      this.loaded.size < m.parts.length ? "Partial pack" :
      this.nodes !== m.nodes || this.relationships !== m.relationships ? "Pack count mismatch" :
      "Pack counts verified";
    return state + " · " + this.loaded.size + "/" + m.parts.length + " parts · " +
      number(this.nodes) + "/" + number(m.nodes) + " nodes · " +
      number(this.relationships) + "/" + number(m.relationships) + " relationships";
  }

  get estimate() {
    const rest = this.rest;
    const decoded = rest.reduce((total, p) =>
      total + (p.decodedBytes ?? (p.file.endsWith(".gz") ? 5 * p.bytes : p.bytes)), 0);
    const heuristic = rest.some(p => p.decodedBytes == null && p.file.endsWith(".gz"));
    return size(sum(rest)) + " download · " + size(decoded) + " decoded input" +
      (heuristic ? " (estimate using 5× for gzip)" : "") +
      ". Budget roughly " + size(2 * decoded) +
      " for two decoded copies. Loads stream in batches. Engine, indexes and map memory vary.";
  }

  draw(panel: HTMLElement) {
    const m = this.pack;
    panel.replaceChildren();
    function line(text: string) {
      const el = document.createElement("p");
      el.textContent = text;
      panel.append(el);
    }
    line(this.scope);
    line("Snapshot " + (m.revision ?? "unknown (legacy pack)") + " · " +
      size(m.bytes - sum(this.rest)) + " of " + size(m.bytes) + " packaged bytes loaded.");
    line("Queries see the local graph. Required parts are inferred from named layers. " +
      "Broad or dynamic queries can miss unloaded rows. Rerun after loading more.");
    if (this.rest.length) line(this.estimate);
    line("Source coverage depends on the original regions, dates and filters.");
    if (m.timetable || m.store === "pdx") panel.append(coverageNotice(m.timetable));
    const table = document.createElement("table");
    const header = table.createTHead().insertRow();
    for (const title of ["Part", "Needed", "State", "Rows", "Pack size"]) {
      const th = document.createElement("th");
      th.scope = "col";
      th.textContent = title;
      header.append(th);
    }
    const body = table.createTBody();
    for (const p of m.parts) {
      const row = body.insertRow();
      const state = this.loaded.has(p.id) ? "Loaded" : this.loading.has(p.id) ? "Loading" :
        this.failed.has(p.id) ? "Failed" : "Available";
      for (const value of [p.id, this.required.has(p.id) ? "Yes" : "", state, number(p.count), size(p.bytes)]) {
        row.insertCell().textContent = value;
      }
    }
    panel.append(table);
  }
}
