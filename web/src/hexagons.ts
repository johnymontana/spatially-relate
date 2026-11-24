/** Hexagon fusion: two labels that share no key and no schema, compared
 * on one H3 lattice. `geo-enrich --predicate h3` links every feature to
 * its cell (`IN_CELL`); a cell is then a place both datasets can be
 * counted at. Each hexagon stands as tall as it holds of the first label
 * and is coloured by how many it holds of the second. Changing the
 * resolution asks the same question of a finer or a coarser lattice. */

import type * as maplibregl from "maplibre-gl";
import type { DeckLayers } from "./deck";
import { TOP_ANCHOR } from "./map";
import type { RunSummary, StoreClient } from "./store/client";
import { cellCounts } from "./store/queries";

export interface HexContext {
  client: StoreClient;
  map: maplibregl.Map;
  deck: () => DeckLayers | null;
  status: (text: string, kind?: "" | "ready" | "error") => void;
  fail: (what: string, e: unknown) => void;
  ensureLoaded: (names: string[]) => Promise<number>;
  landed: (what: string, summary: RunSummary) => Promise<void>;
  nodeLabels: () => string[];
}

/** One cell with what it holds of each label. */
export interface Cell {
  cell: string;
  a: number;
  b: number;
}

/** Few to many, readable on the dark sheet; the first is "none". */
const RAMP: Array<[number, number, number]> = [
  [72, 79, 90],
  [59, 130, 189],
  [64, 182, 173],
  [154, 214, 105],
  [253, 231, 87],
];

/** An H3 hexagon's edge, in metres, by resolution (its average). */
const EDGE_M: Record<number, number> = { 7: 1220, 8: 461, 9: 174, 10: 66, 11: 25 };

function el<T extends HTMLElement = HTMLElement>(id: string): T {
  return document.getElementById(id) as T;
}

/** Which class of the ramp a count falls in: 0 for none, then quartiles
 * of the largest count. */
export function rampClass(n: number, most: number): number {
  if (n <= 0 || most <= 0) return 0;
  return Math.min(RAMP.length - 1, 1 + Math.floor(((n - 1) / most) * (RAMP.length - 1)));
}

export class Hexagons {
  private cells: Cell[] = [];

  constructor(private ctx: HexContext) {
    el("hex-show").addEventListener("click", () => void this.show());
    el("hex-clear").addEventListener("click", () => this.clear());
    el("hex-res").addEventListener("change", () => {
      if (this.cells.length > 0) void this.show();
    });
  }

  /** The cells drawn (for the tests). */
  get drawn(): Cell[] {
    return this.cells;
  }

  /** Refill the label pickers from what the store can draw. */
  refreshLabels(): void {
    const labels = this.ctx.nodeLabels().filter((l) => l !== "H3Cell");
    for (const [id, fallback] of [
      ["hex-height", 0],
      ["hex-color", 1],
    ] as const) {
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
      else if (labels.length > fallback) select.value = labels[fallback];
    }
  }

  /** The store changed. */
  reset(): void {
    this.clear();
    this.refreshLabels();
  }

  clear(): void {
    this.cells = [];
    this.ctx.deck()?.set("hex:cells", null);
    el("hex-info").textContent = "";
    el<HTMLButtonElement>("hex-clear").disabled = true;
  }

  /** A label's count per cell at a resolution, writing the lattice first
   * if the store does not hold it yet (a `geo-enrich` run, recorded). */
  private async counts(label: string, res: number): Promise<Map<string, number>> {
    await this.ctx.ensureLoaded([label, "H3Cell", "IN_CELL"]);
    let rows = await this.ctx.client.rows(cellCounts(label), { res });
    if (rows.length === 0) {
      this.ctx.status(`putting ${label} on the res-${res} lattice (geo-enrich --predicate h3)…`);
      const summary = await this.ctx.client.enrich({ from: label, predicate: "h3", res });
      await this.ctx.landed(`${label} on the lattice`, summary);
      rows = await this.ctx.client.rows(cellCounts(label), { res });
    }
    return new Map(rows.map((r) => [String(r.cell), Number(r.n)]));
  }

  /** Count both labels per cell and draw the hexagons. Returns the cells
   * (the tests and a tour step call this directly). */
  async show(
    heightLabel = el<HTMLSelectElement>("hex-height").value,
    colorLabel = el<HTMLSelectElement>("hex-color").value,
    res = Number(el<HTMLSelectElement>("hex-res").value),
  ): Promise<Cell[]> {
    if (!heightLabel || !colorLabel) {
      this.ctx.status("there are no labels to compare yet: import something first", "error");
      return [];
    }
    try {
      const a = await this.counts(heightLabel, res);
      const b = heightLabel === colorLabel ? a : await this.counts(colorLabel, res);
      const cells: Cell[] = [];
      for (const cell of new Set([...a.keys(), ...b.keys()])) {
        cells.push({ cell, a: a.get(cell) ?? 0, b: b.get(cell) ?? 0 });
      }
      this.cells = cells;
      await this.draw(res);
      const both = cells.filter((c) => c.a > 0 && c.b > 0).length;
      el("hex-info").textContent =
        `${cells.length.toLocaleString()} cells at res ${res}: height is ${heightLabel} ` +
        `(most in one cell: ${Math.max(0, ...cells.map((c) => c.a))}), colour is ${colorLabel} ` +
        `(most: ${Math.max(0, ...cells.map((c) => c.b))}; grey: none). ` +
        `${both.toLocaleString()} cells hold both.`;
      el<HTMLButtonElement>("hex-clear").disabled = false;
      this.ctx.status(`hexagons: ${cells.length} cells at res ${res}`, "ready");
      return cells;
    } catch (e) {
      this.ctx.fail("hexagons", e);
      return [];
    }
  }

  private async draw(res: number): Promise<void> {
    const deck = this.ctx.deck();
    if (!deck) return;
    // deck.gl's H3 layer brings h3-js with it: loaded when first needed.
    const { H3HexagonLayer } = await import("@deck.gl/geo-layers");
    const mostA = Math.max(1, ...this.cells.map((c) => c.a));
    const mostB = Math.max(1, ...this.cells.map((c) => c.b));
    // The tallest cell stands four of its own edges high.
    const perFeature = ((EDGE_M[res] ?? 174) * 4) / mostA;
    deck.set(
      "hex:cells",
      new H3HexagonLayer<Cell>({
        id: "hex:cells",
        data: this.cells,
        getHexagon: (c) => c.cell,
        extruded: true,
        getElevation: (c) => c.a * perFeature,
        getFillColor: (c) => [...RAMP[rampClass(c.b, mostB)], 215] as [number, number, number, number],
        getLineColor: [13, 17, 23, 255],
        lineWidthMinPixels: 1,
        pickable: true,
        // @ts-expect-error `beforeId` is read by the MapLibre overlay, not typed on the layer.
        beforeId: TOP_ANCHOR,
      }),
    );
    if (this.ctx.map.getPitch() < 20) this.ctx.map.easeTo({ pitch: 50, bearing: -15 });
  }
}
