// Example local reader for fixtures/terrain/ramp.tif. The fixture uses
// little-endian classic TIFF with one uncompressed 8-bit tile and an
// EPSG:4326 area transform. Use a full decoder for other encodings.
export function rampReader(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const u16 = p => view.getUint16(p, true);
  const u32 = p => view.getUint32(p, true);
  const f64 = p => view.getFloat64(p, true);
  const check = ok => { if (!ok) throw new Error("Expected the uncompressed, single-tile ramp COG"); };
  check(u16(0) === 0x4949 && u16(2) === 42);
  const ifd = u32(4);
  const tags = new Map();
  for (let i = 0; i < u16(ifd); i++) {
    const p = ifd + 2 + 12 * i;
    tags.set(u16(p), { type: u16(p+2), count: u32(p+4), value: u32(p+8) });
  }
  const tag = id => {
    check(tags.has(id));
    return tags.get(id).value;
  };
  const width = tag(256), height = tag(257), stride = tag(322);
  check(tag(258) === 8 && tag(259) === 1 && tag(277) === 1 && tag(339) === 1);
  check(width <= stride && height <= tag(323) && tags.get(324).count === 1);
  check(tag(325) === stride * tag(323) && tag(324) + tag(325) <= bytes.byteLength);
  const keys = tag(34735), geo = new Map();
  for (let i = 0; i < u16(keys + 6); i++) {
    const p = keys + 8 + i * 8;
    if (u16(p+2) === 0) geo.set(u16(p), u16(p+6));
  }
  check(geo.get(2048) === 4326 && geo.get(1025) === 1);
  const origin = tag(33922), scale = tag(33550);
  check(f64(origin) === 0 && f64(origin+8) === 0);
  const affine = [f64(scale), 0, f64(origin+24), 0, -f64(scale+8), f64(origin+32)];
  const spec = { source: "synthetic ramp", layer: "dem", kind: "ground",
    frame: "WGS84", datum: "D", units: "m", pixel: "corner", affine, width, height, noData: 255 };
  return { spec, pixels: {
    readWindow({ x, y, width: w, height: h, signal }) {
      signal?.throwIfAborted();
      check(x >= 0 && y >= 0 && x + w <= width && y + h <= height);
      const data = new Uint8Array(w*h);
      for (let j = 0; j < h; j++) {
        const offset = tag(324) + (y+j) * stride + x;
        data.set(bytes.subarray(offset, offset+w), j*w);
      }
      return { data };
    },
  }};
}
