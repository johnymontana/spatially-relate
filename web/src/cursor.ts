/** The map canvas's cursor. The deck.gl overlay shares the canvas and
 * re-applies a cursor of its own on every pointer event, so the app's
 * choice is kept here and the overlay is told to ask for it. */

import type * as maplibregl from "maplibre-gl";

let wanted = "";

/** Set the cursor ("" for the map's default grab hand). */
export function setCursor(map: maplibregl.Map, cursor: string): void {
  wanted = cursor;
  map.getCanvas().style.cursor = cursor;
}

/** What the canvas cursor should be right now. */
export function currentCursor(): string {
  return wanted;
}
