// Model a deliberately narrow, independently verifiable CSV contract.
// Do not use split() as a general-purpose CSV parser.
export const bounds = "-122.68,45.51,-122.66,45.53";

export function expectedRows(bytes, east) {
  const lines = new TextDecoder("utf-8", { fatal: true }).decode(bytes).replace(/\r?\n$/, "").split(/\r?\n/);
  if (lines.shift() !== "id,kind,lon,lat" || !lines.length || lines.length > 500) {
    throw Error("Expected id,kind,lon,lat and 1–500 unquoted rows.");
  }
  const seen = new Set();
  const decimal = /^-?\d+(?:\.\d{1,7})?$/;
  const word = /^[A-Za-z][A-Za-z0-9_-]{0,39}$/;
  const [west, south, right, north] = bounds.split(",").map(Number);
  const rows = lines.map((line, index) => {
    const [id, kind, x, y, extra] = line.split(",");
    if (extra !== undefined || !word.test(id) || !word.test(kind) || seen.has(id) ||
        /^(true|false|null)$/i.test(id) || /^(true|false|null)$/i.test(kind) ||
        !decimal.test(x) || !decimal.test(y) || Math.abs(+x) > 180 || Math.abs(+y) > 90) {
      throw Error("Invalid row or duplicate ID at line " + (index + 2));
    }
    seen.add(id);
    return [id, id, kind, +x, +y];
  }).filter(([, , , x, y]) => !east || (west <= x && x <= right && south <= y && y <= north));
  if (!rows.length) throw Error("No assets in the selected area.");
  return rows;
}

export function checkpoint(result, offset) {
  const { status, nextOffset, skipped, warnings, ontologyWarning } = result;
  if (status === "capacity") throw Error("Capacity stop. Check storage before replaying this window.");
  if (status === "failed") throw Error("Failed window. Inspect the committed rows before retrying.");
  if (status === "dry-run") throw Error("Dry run only. No data checkpoint.");
  if (skipped || warnings.length || ontologyWarning) {
    throw Error("Inspect before continuing. Skipped " + skipped + ". " +
      (ontologyWarning || warnings.join(" ")));
  }
  if (status === "complete") return null;
  if (status !== "window" || !Number.isSafeInteger(nextOffset) || nextOffset <= offset) {
    throw Error("Missing or non-advancing cursor.");
  }
  return nextOffset;
}
