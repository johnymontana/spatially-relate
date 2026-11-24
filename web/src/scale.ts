/** Colour scales for a layer's features: a numeric property is cut into
 * five quantile classes on a sequential ramp, anything else takes its
 * seven most common values on categorical colours with the rest as
 * "other". One scale gives the map its paint expression and the panel
 * its legend, so the two cannot disagree. */

import type * as maplibregl from "maplibre-gl";
import { LAYER_COLORS } from "./map";

/** Low to high, chosen to stay readable on the dark basemap. */
const SEQUENTIAL = ["#3b528b", "#21918c", "#5ec962", "#b5de2b", "#fde725"];
const MISSING = "#6e7681";
const MAX_CATEGORIES = 7;

export type Scale =
  | { kind: "numeric"; prop: string; breaks: number[]; colors: string[] }
  | { kind: "categorical"; prop: string; values: string[]; colors: string[] };

/** The properties of these features a layer can be styled by, with
 * whether each is numeric. */
export function styleProps(features: GeoJSON.Feature[]): Array<{ name: string; numeric: boolean }> {
  const seen = new Map<string, { n: number; numeric: number }>();
  for (const f of features.slice(0, 2000)) {
    for (const [name, value] of Object.entries(f.properties ?? {})) {
      if (["key", "label", "type", "from", "to", "straight", "id"].includes(name)) continue;
      if (value === null || typeof value === "object") continue;
      const s = seen.get(name) ?? { n: 0, numeric: 0 };
      s.n += 1;
      if (typeof value === "number") s.numeric += 1;
      seen.set(name, s);
    }
  }
  return [...seen]
    .map(([name, s]) => ({ name, numeric: s.numeric === s.n }))
    .sort((a, b) => a.name.localeCompare(b.name));
}

export function buildScale(features: GeoJSON.Feature[], prop: string): Scale | null {
  const values = features.map((f) => f.properties?.[prop]).filter((v) => v !== null && v !== undefined);
  if (values.length === 0) return null;
  if (values.every((v) => typeof v === "number")) {
    const sorted = (values as number[]).slice().sort((a, b) => a - b);
    // Quantile breaks, de-duplicated (a skewed property has fewer classes).
    const breaks: number[] = [];
    for (let i = 1; i < SEQUENTIAL.length; i++) {
      const q = sorted[Math.floor((i * (sorted.length - 1)) / SEQUENTIAL.length)];
      if (q > sorted[0] && (breaks.length === 0 || q > breaks[breaks.length - 1])) breaks.push(q);
    }
    const step = (SEQUENTIAL.length - 1) / Math.max(1, breaks.length);
    const colors = Array.from(
      { length: breaks.length + 1 },
      (_, i) => SEQUENTIAL[Math.round(i * step)],
    );
    return { kind: "numeric", prop, breaks, colors };
  }
  const counts = new Map<string, number>();
  for (const v of values) counts.set(String(v), (counts.get(String(v)) ?? 0) + 1);
  const top = [...counts].sort((a, b) => b[1] - a[1]).slice(0, MAX_CATEGORIES);
  return {
    kind: "categorical",
    prop,
    values: top.map(([v]) => v),
    colors: top.map((_, i) => LAYER_COLORS[i % LAYER_COLORS.length]),
  };
}

/** The scale as a MapLibre colour expression. */
export function scaleExpression(scale: Scale): maplibregl.ExpressionSpecification {
  const value = ["get", scale.prop];
  if (scale.kind === "numeric") {
    const stepped =
      scale.breaks.length === 0
        ? scale.colors[0]
        : ["step", ["to-number", value], scale.colors[0], ...scale.breaks.flatMap((b, i) => [b, scale.colors[i + 1]])];
    return ["case", ["==", ["typeof", value], "number"], stepped, MISSING] as never;
  }
  return [
    "match",
    ["to-string", value],
    ...scale.values.flatMap((v, i) => [v, scale.colors[i]]),
    MISSING,
  ] as never;
}

function compact(n: number): string {
  return Math.abs(n) >= 1000 || Number.isInteger(n) ? Math.round(n).toLocaleString() : n.toFixed(1);
}

/** The scale's legend: a colour and what it stands for, in order. */
/** A line's width under a scale, as a style expression: a numeric scale
 * weights the line by its class (a flow map, a dual graph whose links
 * are as heavy as the boundary two polygons share); a categorical one
 * leaves it at `base`. */
export function widthExpression(
  scale: Scale | null | undefined,
  base: number,
): maplibregl.ExpressionSpecification | number {
  if (!scale || scale.kind !== "numeric" || scale.breaks.length === 0) return base;
  const steps: Array<number> = [];
  scale.breaks.forEach((b, i) => steps.push(b, base + (i + 1) * 1.1));
  return [
    "step",
    ["to-number", ["get", scale.prop], scale.breaks[0] - 1],
    base,
    ...steps,
  ] as unknown as maplibregl.ExpressionSpecification;
}

export function legend(scale: Scale): Array<{ color: string; label: string }> {
  if (scale.kind === "categorical") {
    return [
      ...scale.values.map((v, i) => ({ color: scale.colors[i], label: v })),
      { color: MISSING, label: "other" },
    ];
  }
  return scale.colors.map((color, i) => ({
    color,
    label:
      i === 0
        ? scale.breaks.length === 0
          ? "all values"
          : `under ${compact(scale.breaks[0])}`
        : i === scale.breaks.length
          ? `${compact(scale.breaks[i - 1])} and over`
          : `${compact(scale.breaks[i - 1])} to ${compact(scale.breaks[i])}`,
  }));
}

/** The class a value falls in (its index into the scale's colours), or
 * -1 when the scale has no class for it. */
export function scaleClass(scale: Scale, value: unknown): number {
  if (scale.kind === "numeric") {
    if (typeof value !== "number") return -1;
    let i = 0;
    while (i < scale.breaks.length && value >= scale.breaks[i]) i += 1;
    return i;
  }
  return scale.values.indexOf(String(value));
}

/** The colour a value takes on the scale. */
export function scaleColor(scale: Scale, value: unknown): string {
  const i = scaleClass(scale, value);
  return i < 0 ? MISSING : scale.colors[i];
}
