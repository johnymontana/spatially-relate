/** Reading a store layer (a label's nodes, or a relationship type) into
 * GeoJSON features, inside the worker. A node's geometry is its `geom`
 * WKT, or its `loc` point. A relationship's is its own `geom` when it
 * has one (a street segment), otherwise the straight line between its
 * endpoints' `loc` points — flagged `straight`, so the map can draw it
 * as an arc. */

import { Frames, geometryToMap, pointOnMap } from "../frames";
import { geometryFromProps, parseWkt } from "../geo";
import { nodePage, relPage } from "./queries";

const PAGE = 5000;

/** The most features one layer puts on the map. */
export const LAYER_CAP = 60_000;

type Row = Record<string, unknown>;
type Run = (cypher: string, params: Record<string, unknown>) => Row[];

export interface LayerRead {
  features: GeoJSON.Feature[];
  /** True when the layer has more features than `LAYER_CAP`. */
  truncated: boolean;
}

/** The properties a map feature carries for styling and tooltips: the
 * scalars, without the convention's geometry columns. */
function scalars(props: Row): Record<string, string | number | boolean> {
  const out: Record<string, string | number | boolean> = {};
  for (const [k, v] of Object.entries(props)) {
    if (k === "geom" || k === "bbox" || k === "loc") continue;
    if (typeof v === "string" || typeof v === "number" || typeof v === "boolean") {
      out[k] = v;
    }
  }
  return out;
}

function paged(run: Run, statement: string, each: (row: Row) => void): boolean {
  let after = -1;
  let seen = 0;
  for (;;) {
    const rows = run(statement, { after, limit: PAGE });
    for (const row of rows) {
      each(row);
      seen += 1;
      if (seen >= LAYER_CAP) return true;
    }
    if (rows.length < PAGE) return false;
    after = Number(rows[rows.length - 1].id);
  }
}

export function readNodeLayer(run: Run, label: string, frames: Frames): LayerRead {
  const features: GeoJSON.Feature[] = [];
  const truncated = paged(run, nodePage(label), (row) => {
    const props = (row.props ?? {}) as Row;
    const geometry = geometryFromProps(props, frames);
    if (!geometry) return;
    features.push({
      type: "Feature",
      id: Number(row.id),
      geometry,
      properties: { ...scalars(props), label },
    });
  });
  return { features, truncated };
}

export function readRelLayer(run: Run, type: string, frames: Frames): LayerRead {
  const features: GeoJSON.Feature[] = [];
  const truncated = paged(run, relPage(type), (row) => {
    const props = (row.props ?? {}) as Row;
    let geometry: GeoJSON.Geometry | null = null;
    let straight = false;
    if (typeof props.geom === "string") {
      geometry = parseWkt(props.geom);
      // A relationship's own geometry is in its own frame (a stored
      // route names it), else in the frame of the node it starts at.
      const frame = props.frame ?? row.fromFrame;
      if (geometry && typeof frame === "string" && frame) {
        geometry = geometryToMap(frames.get(frame), geometry);
      }
    }
    if (!geometry) {
      const from = pointOnMap(frames, row.fromLoc, row.fromFrame);
      const to = pointOnMap(frames, row.toLoc, row.toFrame);
      if (from && to) {
        // An arc lifts a long link off a crowded map. Inside one local
        // frame the link is a few metres of floor and the plan is the
        // picture: it stays a flat line there.
        const onePlan = typeof row.fromFrame === "string" && row.fromFrame === row.toFrame;
        straight = !onePlan;
        geometry = { type: "LineString", coordinates: [from, to] };
      }
    }
    if (!geometry) return;
    features.push({
      type: "Feature",
      id: Number(row.id),
      geometry,
      properties: {
        ...scalars(props),
        type,
        from: (row.from as string) ?? null,
        to: (row.to as string) ?? null,
        fromLabel: (row.fromLabel as string) ?? null,
        toLabel: (row.toLabel as string) ?? null,
        straight,
      },
    });
  });
  return { features, truncated };
}
