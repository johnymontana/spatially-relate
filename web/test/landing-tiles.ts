/** Synthetic Overture-style vector tiles. Exercise archive range reads and
 * geometry decoding in the browser without querying external services. */
import type { Page } from "@playwright/test";
import { zxyToTileId } from "pmtiles";
import { PbfWriter } from "pbf";

// Small PMTiles v3 archive, one root entry per uncompressed MVT.
function pack(tiles: Map<number, Uint8Array>, zoom: number): Uint8Array {
  const rows = [...tiles].sort(([a], [b]) => a - b);
  const dir = new PbfWriter();
  dir.writeVarint(rows.length);
  rows.forEach(([id], i) => dir.writeVarint(id - (rows[i - 1]?.[0] ?? 0)));
  rows.forEach(() => dir.writeVarint(1)); // run lengths
  rows.forEach(([, data]) => dir.writeVarint(data.length));
  rows.forEach((_, i) => dir.writeVarint(i === 0 ? 1 : 0)); // contiguous offsets
  const root = dir.finish();
  const size = rows.reduce((n, [, data]) => n + data.length, 0);
  const header = Buffer.alloc(127);
  header.write("PMTiles");
  header[7] = 3;
  const metadata = header.length + root.length;
  const data = metadata + 2;
  const n = rows.length;
  [127, root.length, metadata, 2, data, 0, data, size, n, n, n].forEach((v, i) =>
    header.writeUInt32LE(v, 8 + 8 * i),
  );
  header.set([1, 1, 1, 1, zoom, zoom], 96); // clustered, plain, plain, MVT
  header.writeInt32LE(-1800000000, 102);
  header.writeInt32LE(-850000000, 106);
  header.writeInt32LE(1800000000, 110);
  header.writeInt32LE(850000000, 114);
  return Buffer.concat([header, root, Buffer.from("{}"), ...rows.map(([, bytes]) => bytes)]);
}

type Point = [number, number];
type Row = { properties: Record<string, string>; points: Point[] };
type Layers = Map<string, Row[]>;

// Our fixture needs only points, straight streets and rectangular buildings.
// A single point is a MoveTo, followed by LineTo and ClosePath when needed.
function encode(layers: Layers) {
  const tile = new PbfWriter();
  for (const [name, rows] of layers) {
    const layer = new PbfWriter();
    layer.writeVarintField(15, 2);
    layer.writeStringField(1, name);
    const keys = [...new Set(rows.flatMap((row) => Object.keys(row.properties)))];
    const values = [...new Set(rows.flatMap((row) => Object.values(row.properties)))];
    for (const key of keys) layer.writeStringField(3, key);
    for (const value of values) layer.writeMessage(4, (v, p) => p.writeStringField(1, v), value);
    for (const { properties, points } of rows) {
      const p = new PbfWriter();
      const tags = Object.entries(properties).flatMap(([k, v]) => [keys.indexOf(k), values.indexOf(v)]);
      p.writePackedVarint(2, tags);
      p.writeVarintField(3, Math.min(3, points.length));
      const commands = [9];
      const zigzag = (n: number) => (n << 1) ^ (n >> 31);
      for (const [i, [x, y]] of points.entries()) {
        const [a, b] = points[i - 1] ?? [0, 0];
        if (i === 1) commands.push((points.length - 1) * 8 + 2);
        commands.push(zigzag(x - a), zigzag(y - b));
      }
      if (points.length > 2) commands.push(15);
      p.writePackedVarint(4, commands);
      layer.writeBytesField(2, p.finish());
    }
    tile.writeBytesField(3, layer.finish());
  }
  return tile.finish();
}

function fixture(theme: string) {
  const zoom = theme === "base" ? 13 : 14;
  const tiles = new Map<number, Layers>();
  function city(name: string, lon: number, lat: number, columns: number) {
    const n = 2 ** zoom,
      phi = (lat * Math.PI) / 180;
    const west = n * (lon / 360 + 0.5),
      north = (n * (1 - Math.asinh(Math.tan(phi)) / Math.PI)) / 2;
    const metres = (40075016.686 * Math.cos(phi)) / n;
    function add(layer: string, id: string, props: Record<string, string>, ...coords: Point[]) {
      const x = Math.floor(west + coords[0][0] / metres),
        y = Math.floor(north + coords[0][1] / metres);
      const index = zxyToTileId(zoom, x, y);
      const layers = tiles.get(index) ?? new Map<string, Row[]>();
      const rows = layers.get(layer) ?? [];
      const points = coords.map(([a, b]): Point => [
        Math.round((west - x + a / metres) * 4096),
        Math.round((north - y + b / metres) * 4096),
      ]);
      rows.push({ points, properties: { id, ...props } });
      layers.set(layer, rows);
      tiles.set(index, layers);
    }
    for (let i = 0; i < 3 * columns; i++) {
      const col = i % columns,
        row = Math.floor(i / columns);
      const x = (col - (columns - 1) / 2) * 108 - 15,
        y = (row - 1) * 108;
      const id = name + "-" + i;
      if (theme === "places") {
        add("place", "p-" + id, { "@name": name + " Café " + (i + 1), basic_category: "coffee_shop" }, [
          x,
          y,
        ]);
      } else if (theme === "addresses" && i < 6) {
        // The first address shares its key with a building. Keys are scoped to labels.
        const addressId = (i === 0 ? "b-" : "a-") + id;
        add("address", addressId, { number: String(i + 1), street: "Test Street" }, [x, y]);
      } else if (theme === "buildings" && i < 6) {
        add(
          "building",
          "b-" + id,
          { "@name": "Building " + i },
          [x - 20, y - 20],
          [x + 20, y - 20],
          [x + 20, y + 20],
          [x - 20, y + 20],
        );
      } else if (theme === "base") {
        if (col === 1)
          add("infrastructure", "s-" + id, { class: "bus_stop", "@name": "Stop " + row }, [x + 28, y]);
        if (i === 0)
          add(
            "land_use",
            "g-" + id,
            { class: "park", "@name": "Test Park" },
            [-30, -30],
            [30, -30],
            [30, 30],
            [-30, 30],
          );
      } else if (theme === "transportation") {
        add("connector", id, {}, [x, y]);
        const street = (to: number, end: Point) =>
          add(
            "segment",
            "r-" + id + "-" + to,
            {
              "@name": "Street " + i,
              subtype: "road",
              class: "residential",
              connectors: JSON.stringify([
                { connector_id: id, at: 0 },
                { connector_id: name + "-" + to, at: 1 },
              ]),
            },
            [x, y],
            end,
          );
        if (col + 1 < columns) street(i + 1, [x + 108, y]);
        if (row < 2) street(i + columns, [x, y + 108]);
      }
    }
  }
  city("Portland", -122.6783, 45.519, 4);
  city("Paris", 2.3522, 48.8566, 3);
  return pack(new Map([...tiles].map(([key, layers]) => [key, encode(layers)])), zoom);
}

export async function mockTiles(page: Page) {
  const archives = new Map<string, Uint8Array>();
  const headers = {
    "Access-Control-Allow-Origin": "*",
    "Access-Control-Allow-Headers": "*",
    "Access-Control-Expose-Headers": "*",
  };
  await page.route(/^https:\/\//, async (route) => {
    const req = route.request();
    const { host, pathname } = new URL(req.url());
    if (req.method() === "OPTIONS") return route.fulfill({ status: 204, headers });
    if (host === "stac.overturemaps.org")
      return route.fulfill({ headers, json: { latest: "2026-12-16.0" } });
    if (host === "nominatim.openstreetmap.org")
      return route.fulfill({
        headers,
        json: [{ display_name: "Paris, France", lon: "2.3522", lat: "48.8566" }],
      });
    const overture =
      host === "overturemaps-extras-us-west-2.s3.us-west-2.amazonaws.com" &&
      pathname.startsWith("/tiles/2026-12-16.0/");
    if (overture || host === "data.source.coop") {
      const theme = pathname.split("/").at(-1)!.replace(".pmtiles", "");
      if (!archives.has(theme))
        archives.set(theme, theme === "v4" ? pack(new Map(), 14) : fixture(theme));
      const archive = archives.get(theme)!;
      const range = req.headers().range?.match(/^bytes=(\d+)-(\d+)$/);
      if (!range) return route.fulfill({ status: 416, headers });
      const start = Number(range[1]),
        end = Math.min(Number(range[2]) + 1, archive.length);
      return route.fulfill({
        status: 206,
        headers: { ...headers, "Content-Range": `bytes ${start}-${end - 1}/${archive.length}` },
        body: Buffer.from(archive.subarray(start, end)),
      });
    }
    if (host === "tile.openstreetmap.org")
      return route.fulfill({
        headers,
        contentType: "image/svg+xml",
        body: '<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256"/>',
      });
    return route.abort();
  });
}
