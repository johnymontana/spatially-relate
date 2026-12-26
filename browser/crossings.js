import { OverlayCursor, assessCrossing, deriveGeometry } from "./generated/relate_geo_web.js";

function* overlayWindows(input, segments = 1024) {
  if (!Number.isInteger(segments) || segments <= 0 || segments > 0xffffffff) {
    throw new RangeError("Expected a positive 32-bit segment limit");
  }
  const cursor = new OverlayCursor(JSON.stringify(input));
  try {
    let window;
    do {
      window = JSON.parse(cursor.advance(segments));
      yield window;
    } while (!window.complete);
  } finally {
    cursor.free();
  }
}

export const crossings = {
  deriveGeometry(operation, request) {
    return JSON.parse(deriveGeometry(operation, JSON.stringify(request)));
  },
  overlayWindows,
  overlay(input) {
    return Array.from(overlayWindows(input, 0xffffffff)).flatMap(w => w.rows);
  },
  assessCrossing(input) {
    return JSON.parse(assessCrossing(JSON.stringify(input)));
  },
};

/** Union interior coverage over one part, e.g. all forest targets. */
export function interiorMetres(rows) {
  let total = 0, end = 0;
  for (const row of rows.filter(r => r.kind === "inside").sort((a, b) => a.startM - b.startM)) {
    if (row.route !== rows[0].route || row.part !== rows[0].part) {
      throw new Error("Expected one route part");
    }
    total += Math.max(0, row.endM - Math.max(row.startM, end));
    end = Math.max(row.endM, end);
  }
  return total;
}
