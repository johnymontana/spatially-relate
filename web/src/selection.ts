/** The shared selection: one set of stored nodes, each named by its label
 * and `key`, that every view reads and writes. A lasso on the map, a
 * click in the graph view and a row of a query result all select the
 * same things; the map rings them, the graph view marks them, the result
 * table highlights their rows. */

/** One stored node, by the convention's identity: its label and `key`. */
export interface Ref {
  label: string;
  key: string;
}

export function refId(ref: Ref): string {
  return `${ref.label}\u0000${ref.key}`;
}

export class Selection {
  private items = new Map<string, Ref>();
  private listeners: Array<(refs: Ref[]) => void> = [];

  /** Call `listener` now and whenever the selection changes. */
  on(listener: (refs: Ref[]) => void): void {
    this.listeners.push(listener);
  }

  get size(): number {
    return this.items.size;
  }

  list(): Ref[] {
    return [...this.items.values()];
  }

  has(label: string, key: string): boolean {
    return this.items.has(refId({ label, key }));
  }

  /** Replace the selection. */
  set(refs: Ref[]): void {
    this.items = new Map(refs.map((r) => [refId(r), r]));
    this.changed();
  }

  /** Add a node, or take it out if it is selected already. */
  toggle(ref: Ref): void {
    const id = refId(ref);
    if (!this.items.delete(id)) this.items.set(id, ref);
    this.changed();
  }

  clear(): void {
    if (this.items.size === 0) return;
    this.items.clear();
    this.changed();
  }

  private changed(): void {
    const refs = this.list();
    for (const listener of this.listeners) listener(refs);
  }
}

/** Whether a position is inside a polygon's outer ring (ray casting;
 * positions in one coordinate system, here map longitude and latitude). */
export function inRing(at: [number, number], ring: number[][]): boolean {
  let inside = false;
  for (let i = 0, j = ring.length - 1; i < ring.length; j = i++) {
    const [xi, yi] = ring[i];
    const [xj, yj] = ring[j];
    if (yi > at[1] !== yj > at[1] && at[0] < ((xj - xi) * (at[1] - yi)) / (yj - yi) + xi) {
      inside = !inside;
    }
  }
  return inside;
}

/** One position that stands for a feature: a point's own, the middle
 * vertex of a line, the centre of a polygon's bounding box. */
export function anchor(geometry: GeoJSON.Geometry): [number, number] | null {
  switch (geometry.type) {
    case "Point":
      return geometry.coordinates as [number, number];
    case "MultiPoint":
    case "LineString": {
      const c = geometry.coordinates;
      return c.length > 0 ? (c[Math.floor(c.length / 2)] as [number, number]) : null;
    }
    case "MultiLineString":
      return anchor({ type: "LineString", coordinates: geometry.coordinates[0] ?? [] });
    case "Polygon":
    case "MultiPolygon": {
      const ring =
        geometry.type === "Polygon" ? geometry.coordinates[0] : geometry.coordinates[0]?.[0];
      if (!ring || ring.length === 0) return null;
      let w = Infinity;
      let s = Infinity;
      let e = -Infinity;
      let n = -Infinity;
      for (const [x, y] of ring) {
        w = Math.min(w, x);
        e = Math.max(e, x);
        s = Math.min(s, y);
        n = Math.max(n, y);
      }
      return [(w + e) / 2, (s + n) / 2];
    }
    default:
      return null;
  }
}
