/** A view in a link: where the camera is, which layers show and how they
 * are styled, and the query in the console, in the page's URL hash. The
 * store travels in the query string (`?store=`), as it always has; the
 * hash carries what the reader was looking at.
 *
 *   #v=-122.6785,45.519,15,0,0&on=n:Building,r:SEGMENT&off=n:Place
 *    &c=n:Building~height&h=n:Building~height&q=MATCH%20…
 *
 * Opening the link opens the store, moves the camera, shows and styles
 * the layers, and puts the query in the console (run only if it reads). */

export interface SharedView {
  /** longitude, latitude, zoom, pitch, bearing. */
  view?: [number, number, number, number, number];
  /** Layer ids shown (`n:<label>`, `r:<type>`). */
  on: string[];
  /** Layer ids hidden. */
  off: string[];
  /** Layer id → the property it is coloured by. */
  colorBy: Record<string, string>;
  /** Layer id → the numeric property its polygons stand up by. */
  heightBy: Record<string, string>;
  /** The console's query. */
  query?: string;
}

const round = (v: number, places: number): number => Number(v.toFixed(places));

/** `id~prop` pairs, comma-separated (neither a layer id nor a property
 * name of the convention holds a `~` or a comma; anything else is encoded). */
function pairs(map: Record<string, string>): string {
  return Object.entries(map)
    .map(([id, prop]) => `${encodeURIComponent(id)}~${encodeURIComponent(prop)}`)
    .join(",");
}

function unpairs(text: string | null): Record<string, string> {
  const out: Record<string, string> = {};
  for (const item of (text ?? "").split(",")) {
    const [id, prop] = item.split("~").map(decodeURIComponent);
    if (id && prop) out[id] = prop;
  }
  return out;
}

const list = (ids: string[]): string => ids.map(encodeURIComponent).join(",");
const unlist = (text: string | null): string[] =>
  (text ?? "").split(",").filter(Boolean).map(decodeURIComponent);

/** The hash for a view (without the leading `#`). */
export function encodeView(s: SharedView): string {
  const parts: string[] = [];
  if (s.view) {
    const [lon, lat, zoom, pitch, bearing] = s.view;
    parts.push(
      `v=${round(lon, 6)},${round(lat, 6)},${round(zoom, 2)},${round(pitch, 0)},${round(bearing, 0)}`,
    );
  }
  if (s.on.length > 0) parts.push(`on=${list(s.on)}`);
  if (s.off.length > 0) parts.push(`off=${list(s.off)}`);
  if (Object.keys(s.colorBy).length > 0) parts.push(`c=${pairs(s.colorBy)}`);
  if (Object.keys(s.heightBy).length > 0) parts.push(`h=${pairs(s.heightBy)}`);
  if (s.query?.trim()) parts.push(`q=${encodeURIComponent(s.query.trim())}`);
  return parts.join("&");
}

/** The view a hash describes; null when it describes none. */
export function decodeView(hash: string): SharedView | null {
  const text = hash.replace(/^#/, "");
  if (!text) return null;
  const fields = new Map<string, string>();
  for (const part of text.split("&")) {
    const at = part.indexOf("=");
    if (at > 0) fields.set(part.slice(0, at), part.slice(at + 1));
  }
  if (fields.size === 0) return null;
  const out: SharedView = {
    on: unlist(fields.get("on") ?? null),
    off: unlist(fields.get("off") ?? null),
    colorBy: unpairs(fields.get("c") ?? null),
    heightBy: unpairs(fields.get("h") ?? null),
  };
  const v = (fields.get("v") ?? "").split(",").map(Number);
  if (v.length === 5 && v.every(Number.isFinite)) {
    out.view = v as SharedView["view"];
  }
  const q = fields.get("q");
  if (q) {
    try {
      out.query = decodeURIComponent(q);
    } catch {
      // A mangled query is left out; the rest of the view still applies.
    }
  }
  return out;
}
