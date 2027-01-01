import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { createHash } from "node:crypto";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { deflateSync, gzipSync } from "node:zlib";
import { openRaster } from "../raster.js";
import { openZarr, sha256Verifier } from "../zarr.js";

const assets = { rasterWasm: readFileSync(new URL("../generated/relate_geo_raster_bg.wasm", import.meta.url)) };
const fixtures = new URL("../../fixtures/zarr/", import.meta.url);
const MISSING = -32768;

// The formula of fixtures/zarr/make.py, so that expected values do not come from the reader.
const packed = (month, row, col) => {
  const lat = (90 - 10 * row) * Math.PI / 180, lon = 10 * col * Math.PI / 180;
  if (row === 4 && col === 5 || month === 1 && row >= 10 && col >= 12 && col < 24) return MISSING;
  return Math.round(3000 * Math.cos(lat) ** 2 - 1500 + 400 * Math.cos(lat) * Math.cos(lon + 2 * Math.PI * month / 3));
};
const plane = month => Int16Array.from({ length: 19 * 36 }, (_, i) => packed(month, Math.floor(i / 36), i % 36));
const expectedBand = { layer: "tas", kind: "continuous", frame: "WGS84", datum: "unknown", units: "degC",
  pixel: "center", width: 36, height: 19, affine: [10,0,0,0,-10,90], scale: 0.01, offset: 0, noData: MISSING };

let server, origin, log = [];
before(async () => {
  server = createServer((req, res) => {
    const path = decodeURIComponent(new URL(req.url, "http://x").pathname).slice(1);
    log.push(path);
    try {
      res.end(readFileSync(new URL(path, fixtures)));
    } catch {
      res.writeHead(404).end("<html>not found</html>");
    }
  });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  origin = `http://127.0.0.1:${server.address().port}/`;
});
after(() => server.close());
const chunks = () => log.filter(p => p.includes("/tas/c/")).map(p => p.split("/c/")[1]).sort();

/** A store in memory: metadata objects become JSON, and everything else is served as bytes. */
function memory(files, hits = []) {
  return { hits, fetch: async (url, init) => {
    init.signal?.throwIfAborted();
    const key = decodeURIComponent(new URL(url).pathname).replace("/store/", "");
    hits.push(key);
    const body = files[key];
    if (body === undefined) return new Response("missing", { status: 404 });
    if (typeof body === "number") return new Response("no", { status: body });
    return new Response(ArrayBuffer.isView(body) || typeof body === "string" ? body : JSON.stringify(body));
  } };
}
const STORE = "https://data.example/store";
const bytes = data => new Uint8Array(data.buffer);
const v3 = (shape, chunk, type, extra = {}) => ({ zarr_format: 3, node_type: "array", shape, data_type: type,
  chunk_grid: { name: "regular", configuration: { chunk_shape: chunk } },
  chunk_key_encoding: { name: "default" }, fill_value: 0, attributes: {},
  codecs: [{ name: "bytes", configuration: { endian: "little" } }], ...extra });
function grid(lon, lat, values, extra, type = "float32") {
  const axis = (data, name, units) => ({
    [`${name}/zarr.json`]: v3([data.length], [data.length], "float64", { dimension_names: [name], attributes: { units } }),
    [`${name}/c/0`]: bytes(Float64Array.from(data)) });
  return { ...axis(lon, "lon", "degrees_east"), ...axis(lat, "lat", "degrees_north"),
    "f/zarr.json": v3([lat.length, lon.length], [lat.length, lon.length], type, { dimension_names: ["lat","lon"], ...extra }),
    "f/c/0/0": bytes(values) };
}
const small = (extra, type, values = Float32Array.of(1,2,3,4,5,6)) => grid([10,20,30], [5,-5], values, extra, type);
const open = (files, options) => openZarr(STORE, { array: "f", ...memory(files), ...options });
const all = { x: 0, y: 0, width: 3, height: 2 };
const read = async (files, options) => [...(await (await open(files, options)).slab().pixels.readWindow(all)).data];

test("a Zarr v3 slab gives the same answers as its decoded pixels", async () => {
  const store = await openZarr(origin + "months.zarr", { array: "tas" });
  assert.deepEqual([store.version, store.dataType, store.dimensions, store.shape, store.chunkShape],
    [3, "int16", ["time","lat","lon"], [3,19,36], [1,10,12]]);
  const zones = [
    { id: "greenwich", geometries: ["POLYGON((-34 -34,44 -34,44 44,-34 44,-34 -34))"] },
    { id: "hole", geometries: ["POLYGON((31 31,69 31,69 69,31 69,31 31))"] },
    { id: "south", geometries: ["POLYGON((100 -88,179 -88,179 -12,100 -12,100 -88))"] },
  ];
  // Both seams, both poles, either longitude convention, and the missing cell and chunk.
  const points = [[-5,20],[355,20],[0,20],[-170,0],[190,0],[180,-90],[-180,90],[45,89],[50,50],[150,-40]];
  for (const month of [0, 1, 2]) {
    const { band, pixels } = store.slab({ select: { time: month } });
    assert.deepEqual(band, { ...expectedBand, source: origin + "months.zarr" });
    const remote = await openRaster(band, pixels, assets);
    const local = await openRaster(band, { data: plane(month) }, assets);
    for (const method of ["nearest", "bilinear"]) for (const tileSize of [7, 128]) {
      const request = { frame: "WGS84", points, method };
      assert.deepEqual(await remote.points(request, { tileSize }), await local.points(request, { tileSize }));
    }
    assert.deepEqual(await remote.zones({ frame: "WGS84", zones }), await local.zones({ frame: "WGS84", zones }));
  }
});

test("seam and pole samples on a 0-360 degree grid have the right values", async () => {
  const store = await openZarr(origin + "months.zarr", { array: "tas" });
  const { band, pixels } = store.slab({ select: { time: 2 } });
  const raster = await openRaster(band, pixels, assets);
  const celsius = (row, col) => packed(2, row, col) * 0.01;
  const near = (a, b) => assert.ok(Math.abs(a - b) < 1e-9, `${a} is not ${b}`);
  const { values, quality } = await raster.points({ frame: "WGS84", method: "bilinear",
    points: [[-5,20],[-170,0],[12,90],[-77,-90]] });
  assert.deepEqual([...quality], [0,0,0,0]);
  near(values[0], (celsius(7, 35) + celsius(7, 0)) / 2);
  near(values[1], celsius(9, 19));
  near(values[2], -15);
  near(values[3], -15);
});

test("a query requests only the chunks it touches, once each", async () => {
  log = [];
  const store = await openZarr(origin + "months.zarr", { array: "tas" });
  assert.deepEqual(log.sort(), ["lat/c/0","lat/zarr.json","lon/c/0","lon/zarr.json","tas/zarr.json"]
    .map(p => "months.zarr/" + p));
  const { band, pixels } = store.slab({ select: { time: 2 } });
  const raster = await openRaster(band, pixels, assets);
  const ask = points => raster.points({ frame: "WGS84", points, method: "bilinear" }, { tileSize: 4 });
  log = [];
  await ask([[20,60],[30,50]]);
  assert.deepEqual(chunks(), ["2/0/0"]);
  await ask([[20,60]]);
  assert.equal(log.length, 1, "a cached chunk is not requested again");
  log = [];
  await ask([[-5,60]]); // columns 35 and 0
  assert.deepEqual(chunks(), ["2/0/2"]);
  log = [];
  const whole = { x: 0, y: 0, width: 36, height: 19 };
  const [a, b] = await Promise.all([pixels.readWindow(whole), pixels.readWindow(whole)]);
  assert.deepEqual(a, b);
  assert.deepEqual(chunks(), ["2/0/1","2/1/0","2/1/1","2/1/2"], "concurrent reads share their requests");
  const { usage } = store;
  assert.deepEqual([usage.requests, usage.missingChunks, usage.cachedBytes], [11, 0, 6 * 240 + 19 * 8 + 36 * 8]);
});

test("a missing chunk reads as the fill value and is counted", async () => {
  const store = await openZarr(origin + "months.zarr", { array: "tas" });
  const { pixels } = store.slab({ select: { time: 1 } });
  const window = { x: 10, y: 9, width: 4, height: 2 };
  const { data } = await pixels.readWindow(window);
  assert.deepEqual([...data], [9,10].flatMap(row => [10,11,12,13].map(col => packed(1, row, col))));
  assert.deepEqual([...data.slice(6)], [MISSING, MISSING]);
  const { requests } = store.usage;
  await pixels.readWindow(window);
  assert.deepEqual([store.usage.missingChunks, store.usage.requests], [1, requests]);
  // Zero is an ordinary value in version 3 unless an attribute declares it missing.
  const files = small();
  delete files["f/c/0/0"];
  assert.deepEqual(await read(files), [0,0,0,0,0,0]);
  files["f/zarr.json"].fill_value = "NaN";
  assert.deepEqual(await read(files), Array(6).fill(NaN));
});

test("Zarr v2 with big-endian values and zlib matches the same plane", async () => {
  const store = await openZarr(new URL("plane-v2.zarr/", origin), { array: "/tas" });
  assert.deepEqual([store.version, store.dimensions], [2, ["lat","lon"]]);
  const { band, pixels } = store.slab();
  assert.deepEqual(band, { ...expectedBand, source: origin + "plane-v2.zarr/" });
  const { data } = await pixels.readWindow({ x: 0, y: 0, width: 36, height: 19 });
  assert.deepEqual([...data], [...plane(0)]);
  // Naming the version saves the request for the other one's metadata.
  log = [];
  await openZarr(origin + "plane-v2.zarr", { array: "tas", version: 2 });
  assert.ok(!log.some(p => p.endsWith("zarr.json")));
  await assert.rejects(openZarr(origin + "plane-v2.zarr", { array: "tas", version: 3 }), /No Zarr array at "tas"/);
});

test("data types, byte orders, key encodings and dimension orders", async () => {
  const columns = [1,2,3,4,5,6];
  for (const [type, Type] of Object.entries({ int8: Int8Array, int16: Int16Array, int32: Int32Array,
    uint8: Uint8Array, uint16: Uint16Array, uint32: Uint32Array, float32: Float32Array, float64: Float64Array })) {
    const big = bytes(Type.from(columns)).slice();
    for (let i = 0; i < big.length; i += Type.BYTES_PER_ELEMENT) big.subarray(i, i + Type.BYTES_PER_ELEMENT).reverse();
    assert.deepEqual(await read(small({}, type, Type.from(columns))), columns, type);
    assert.deepEqual(await read(small({ codecs: [{ name: "bytes", configuration: { endian: "big" } }] }, type, big)),
      columns, type);
  }
  assert.deepEqual(await read(small({}, "int64", BigInt64Array.from(columns.map(BigInt)))), columns);
  // Longitude first, a v2-style key and a dimension of length one that needs no selection.
  const files = small();
  files["f/zarr.json"] = v3([1,3,2], [1,2,2], "float32", { dimension_names: ["height","lon","lat"],
    chunk_key_encoding: { name: "v2" }, codecs: [{ name: "bytes", configuration: { endian: "little" } }, { name: "gzip" }] });
  files["f/0.0.0"] = gzipSync(bytes(Float32Array.of(1,4,2,5)));
  files["f/0.1.0"] = gzipSync(bytes(Float32Array.of(3,6,99,99))); // padding past the edge
  assert.deepEqual(await read(files), columns);
});

test("missing-value attributes agree with the stored precision", async () => {
  const values = Float32Array.of(1, 1e20, -999, NaN, 5, 6);
  const files = small({ attributes: { _FillValue: 1e20, missing_value: [-999] } }, "float32", values);
  const { band, pixels } = (await open(files)).slab();
  assert.equal(band.noData, Math.fround(1e20));
  const raster = await openRaster(band, pixels, assets);
  const points = [[10,5],[20,5],[30,5],[10,-5],[20,-5]];
  assert.deepEqual([...(await raster.points({ frame: "WGS84", points })).valid], [1,0,0,0,1]);
  // xarray writes a v3 float _FillValue as base64, and Python may leave a bare NaN in JSON.
  const encoded = Buffer.from(Float64Array.of(1e20).buffer).toString("base64");
  const text = JSON.stringify(v3([2,3], [2,3], "float32", { dimension_names: ["lat","lon"],
    attributes: { note: "NaN \\\"Infinity\\\"", _FillValue: encoded, missing_value: 0 } })).replace(':0}', ":NaN}");
  assert.match(text, /:NaN/);
  const store = await open({ ...files, "f/zarr.json": text });
  assert.equal(store.slab().band.noData, Math.fround(1e20));
  assert.equal(store.attributes.note, "NaN \\\"Infinity\\\"");
  assert.equal(store.slab({ band: { noData: null } }).band.noData, null);
  // A hexadecimal fill value gives the exact bits of a float.
  const gone = small({ fill_value: "0x3fc00000" });
  delete gone["f/c/0/0"];
  assert.deepEqual(await read(gone), Array(6).fill(1.5));
  await assert.rejects(open(small({ attributes: { _FillValue: "none" } })), /f: _FillValue: unsupported value "none"/);
  await assert.rejects(open(small({ attributes: { _Unsigned: "true" } }, "int8", Int8Array.of(1,2,3,4,5,6))), /_Unsigned/);
});

test("unsupported codecs are named before any chunk is requested", async () => {
  const little = { name: "bytes", configuration: { endian: "little" } };
  const cases = [[[little, { name: "lz4" }], "lz4"], [[little, { name: "crc32c" }], "crc32c"],
    [[{ name: "sharding_indexed" }], "sharding_indexed"], [[{ name: "transpose" }, little], "transpose"],
    [[little, { name: "constructor" }], "constructor"]];
  for (const [codecs, name] of cases) {
    const store = memory(small({ codecs }));
    await assert.rejects(openZarr(STORE, { array: "f", fetch: store.fetch }),
      error => error.message.startsWith(`f: unsupported Zarr codec "${name}"`));
    assert.deepEqual(store.hits, ["f/zarr.json"]);
  }
  const old = { zarr_format: 2, shape: [2,3], chunks: [2,3], dtype: "<f4", order: "C", fill_value: null,
    filters: null, compressor: { id: "bz2", level: 1 } };
  const v2 = (meta, options) => open({ ...small(), "f/zarr.json": undefined, "f/.zarray": { ...old, ...meta } }, options);
  await assert.rejects(v2({}), /codec "bz2"/);
  await assert.rejects(v2({ compressor: null, filters: [{ id: "delta" }] }), /codec "delta"/);
  await assert.rejects(v2({ compressor: null, order: "F" }), /memory order "F"/);
  await assert.rejects(v2({ compressor: null, dtype: "<M8[ns]" }), /data type "<M8\[ns\]"/);
  // A caller can supply the decoder that the package does not carry.
  const swapped = bytes(Float32Array.of(1,2,3,4,5,6)).map(b => b ^ 0x5a);
  const configured = [];
  const files = small({ codecs: [little, { name: "xor", configuration: { mask: 0x5a } }, { name: "gzip" }] });
  files["f/c/0/0"] = gzipSync(swapped);
  assert.deepEqual(await read(files, { codecs: { xor: (data, options) => {
    configured.push(options);
    return data.map(b => b ^ options.mask);
  } } }), [1,2,3,4,5,6]);
  assert.deepEqual(configured, [{ mask: 0x5a }]);
});

test("Blosc snappy is refused at open, unless the caller decodes blosc", async () => {
  const options = { clevel: 5, blocksize: 0 };
  // The store of small() in either Zarr version, with one array's compressor named in its metadata.
  const described = (version, name, cname) => {
    const files = small();
    if (version === 3) {
      files[`${name}/zarr.json`].codecs.push({ name: "blosc", configuration: { ...options, cname, shuffle: "shuffle", typesize: 4 } });
      return files;
    }
    return Object.fromEntries(["lon", "lat", "f"].flatMap(path => {
      const { shape, data_type, dimension_names, attributes } = files[`${path}/zarr.json`], origin = shape.map(() => 0);
      return [[`${path}/.zarray`, { zarr_format: 2, shape, chunks: shape, dtype: data_type === "float32" ? "<f4" : "<f8",
        order: "C", fill_value: null, filters: null,
        compressor: path === name ? { id: "blosc", ...options, cname, shuffle: 1 } : null }],
      [`${path}/.zattrs`, { ...attributes, _ARRAY_DIMENSIONS: dimension_names }],
      [`${path}/${origin.join(".")}`, files[`${path}/c/${origin.join("/")}`]]];
    }));
  };
  const isChunk = key => !/\/(zarr\.json|\.zarray|\.zattrs)$/.test(key);
  const affine = [10,0,5,0,-10,10];
  for (const version of [2, 3]) {
    // With an affine no coordinate is read, so nothing but the array itself can be refused.
    for (const extra of [{ affine }, {}]) {
      const store = memory(described(version, "f", "snappy"));
      await assert.rejects(openZarr(STORE, { array: "f", fetch: store.fetch, ...extra }),
        /^Error: f: unsupported Blosc compressor "snappy"/);
      assert.deepEqual(store.hits.filter(isChunk), []);
    }
    const axis = memory(described(version, "lon", "snappy"));
    await assert.rejects(openZarr(STORE, { array: "f", fetch: axis.fetch }),
      /^Error: lon: unsupported Blosc compressor "snappy"/);
    assert.deepEqual(axis.hits.filter(key => key.startsWith("lon/") && isChunk(key)), []);
    // So is an array whose chunk Blosc stored as a plain copy, which needs no snappy to read.
    const values = bytes(Float32Array.of(1,2,3,4,5,6)), key = version === 3 ? "f/c/0/0" : "f/0.0";
    const copy = new Uint8Array([2,1,0x53,4, 24,0,0,0, 24,0,0,0, 40,0,0,0, ...values]);
    const copied = memory({ ...described(version, "f", "snappy"), [key]: copy });
    await assert.rejects(openZarr(STORE, { array: "f", fetch: copied.fetch, affine }),
      /^Error: f: unsupported Blosc compressor "snappy"/);
    assert.deepEqual(copied.hits.filter(isChunk), []);
    assert.deepEqual(await read({ ...described(version, "f", "lz4"), [key]: copy }), [1,2,3,4,5,6]);
    // Other compressors still open, and a caller's decoder may know this one.
    assert.equal((await open(described(version, "f", "lz4"), { affine })).version, version);
    const calls = [];
    assert.deepEqual(await read(described(version, "f", "snappy"), { codecs: { blosc: (data, { cname }) => {
      calls.push([data.length, cname]);
      return data;
    } } }), [1,2,3,4,5,6]);
    assert.deepEqual(calls, [[24, "snappy"]]);
  }
});

test("metadata this reader would misread is refused", async () => {
  const cases = [
    [{ node_type: "group" }, /f: is a Zarr group/], [{ data_type: "float16" }, /data type "float16"/],
    [{ data_type: { name: "numpy.datetime64" } }, /numpy.datetime64/],
    [{ chunk_grid: { name: "rectilinear" } }, /chunk grid "rectilinear"/],
    [{ chunk_key_encoding: { name: "other" } }, /key encoding "other"/],
    [{ storage_transformers: [{ name: "x" }] }, /storage transformers/],
    [{ extra: { must_understand: true } }, /metadata field "extra"/],
    [{ codecs: [] }, /codec "undefined"/], [{ codecs: ["bytes"] }, /byte order/],
    [{ shape: [0,3] }, /positive size/], [{ dimension_names: null }, /does not name its 2 dimensions/],
  ];
  for (const [extra, message] of cases) await assert.rejects(open(small(extra)), message);
  assert.equal((await open(small({ extra: { must_understand: false } }))).version, 3);
  await assert.rejects(open({ "f/zarr.json": "<html>" }), /f\/zarr.json: expected a JSON object/);
  await assert.rejects(open(small(), { array: "../f" }), /Invalid array path/);
});

test("only regular longitude and latitude axes define a grid", async () => {
  const lon = [0,90,180,270], values = new Float32Array(16);
  const gaussian = [85.76, 80.27, 74.74, 69.21];
  await assert.rejects(open(grid(lon, gaussian, values)), /lat: not evenly spaced at index 1/);
  await assert.rejects(open(grid([0,90,180,-90], [60,20,-20,-60], values)), /lon: not evenly spaced/);
  await assert.rejects(open(grid([5,5,5,5], [60,20,-20,-60], values)), /lon: not evenly spaced/);
  await assert.rejects(open(grid([5], [60,20], Float32Array.of(1,2))), /one value has no spacing/);
  const curved = small({ dimension_names: ["rlat","rlon"] });
  await assert.rejects(open(curved), /no regular longitude and latitude among dimensions rlat, rlon/);
  const metres = small();
  metres["lat/zarr.json"].attributes.units = "m";
  await assert.rejects(open(metres), /lat: expected degrees north, found units "m"/);
  const bare = small();
  delete bare["lat/zarr.json"];
  await assert.rejects(open(bare), /No Zarr array at "lat"/);
  // Coordinates kept in single precision still describe a regular grid.
  const tenth = Array.from({ length: 3600 }, (_, i) => Math.fround(i * 0.1));
  const fine = await open(grid(tenth, [1,0], new Float32Array(7200)));
  const { band } = fine.slab();
  assert.ok(Math.abs(band.affine[0] - 0.1) < 1e-8);
  await openRaster(band, { data: new Float32Array(7200) }, assets);
  // An explicit transform needs no coordinate arrays at all.
  const store = memory({ "f/zarr.json": v3([2,3], [2,3], "float32"), "f/c/0/0": small()["f/c/0/0"] });
  const plan = await openZarr(STORE, { array: "f", fetch: store.fetch, dimensions: ["north","east"],
    x: "east", y: "north", affine: [2,0,10,0,-2,50] });
  const local = plan.slab({ band: { frame: "yard", units: "m", pixel: "corner", layer: "floor" } });
  assert.deepEqual([local.band.affine, local.band.frame, local.band.layer], [[2,0,10,0,-2,50], "yard", "floor"]);
  assert.deepEqual(store.hits, ["f/zarr.json"]);
});

test("a selection must name every other dimension", async () => {
  const store = await openZarr(origin + "months.zarr", { array: "tas" });
  assert.throws(() => store.slab(), /select an index from 0 to 2 along "time"/);
  assert.throws(() => store.slab({ select: { time: 3 } }), RangeError);
  assert.throws(() => store.slab({ select: { time: -1 } }), RangeError);
  assert.throws(() => store.slab({ select: { time: 0, lat: 1 } }), /cannot select along "lat"/);
  assert.throws(() => store.slab({ select: { time: 0, level: 1 } }), /cannot select along "level"/);
  assert.throws(() => store.slab({ select: { time: 0 }, band: { width: 2 } }), /"width" comes from the store/);
  const { pixels } = store.slab({ select: { time: 0 } });
  await assert.rejects(pixels.readWindow({ x: 30, y: 0, width: 7, height: 1 }), /Invalid raster window/);
});

test("objects are verified before use, including those that are absent", async () => {
  const digests = {};
  const visit = (path = "") => readdirSync(new URL("months.zarr/" + path, fixtures)).forEach(name => {
    const url = new URL("months.zarr/" + path + name, fixtures);
    if (statSync(url).isDirectory()) visit(path + name + "/");
    else digests[path + name] = createHash("sha256").update(readFileSync(url)).digest("hex");
  });
  visit();
  const get = async (files, time = 1, options = {}) => {
    const store = await openZarr(origin + "months.zarr", { array: "tas", verify: sha256Verifier(files), ...options });
    return store.slab({ select: { time } }).pixels.readWindow({ x: 0, y: 0, width: 36, height: 19 });
  };
  // The omitted chunk 1/1/1 is absent from the list too, so it is an ordinary fill.
  assert.deepEqual([...(await get(digests)).data], [...plane(1)]);
  await assert.rejects(get(new Map(Object.entries({ ...digests, "tas/c/1/0/0": "0".repeat(64) }))),
    /tas\/c\/1\/0\/0: does not match its SHA-256/);
  await assert.rejects(get({ ...digests, "tas/c/1/1/1": "0".repeat(64) }), /listed in the manifest but missing/);
  const { "tas/c/1/0/1": _, ...rest } = digests;
  await assert.rejects(get(rest), /tas\/c\/1\/0\/1: not listed/);
  await assert.rejects(get(digests, 1, { verify: key => key !== "lon/c/0" }), /lon\/c\/0: failed verification/);
});

test("a resolver maps keys to any address and can report an absent object", async () => {
  const files = small(), asked = [];
  const api = new Map(Object.entries(files).map(([key, body]) => [
    `https://storage.example/b/climate/o/${encodeURIComponent("v1/" + key)}?alt=media`, body]));
  const store = await openZarr("https://storage.example/climate/v1?token=secret#part", { array: "f",
    resolve: key => key === "f/c/0/0" ? null : `https://storage.example/b/climate/o/${encodeURIComponent("v1/" + key)}?alt=media`,
    fetch: async (url, init) => {
      asked.push(url);
      assert.equal(init.credentials, "omit");
      const body = api.get(url);
      return new Response(ArrayBuffer.isView(body) ? body : JSON.stringify(body));
    } });
  const { band, pixels } = store.slab();
  assert.equal(band.source, "https://storage.example/climate/v1", "a token never reaches the results");
  assert.deepEqual([...(await pixels.readWindow(all)).data], Array(6).fill(0));
  assert.equal(asked.length, 5);
  // Without a resolver the store's own query accompanies every key.
  const urls = [];
  const signed = memory(files);
  await openZarr(STORE + "/?sig=a%2Fb", { array: "f", fetch: (url, init) => { urls.push(String(url)); return signed.fetch(url, init); } });
  assert.equal(urls[0], STORE + "/f/zarr.json?sig=a%2Fb");
});

test("transport and decoding failures name the object", async () => {
  await assert.rejects(read({ ...small(), "f/c/0/0": 403 }), /f\/c\/0\/0: HTTP 403/);
  await assert.rejects(read({ ...small(), "f/c/0/0": new Uint8Array(23) }), /f\/c\/0\/0: decoded to 23 bytes, expected 24/);
  const gzip = { codecs: [{ name: "bytes", configuration: { endian: "little" } }, { name: "gzip" }] };
  const packedAs = data => ({ ...small(gzip), "f/c/0/0": data });
  await assert.rejects(read(packedAs(new Uint8Array(24))), /f\/c\/0\/0: cannot decode gzip/);
  await assert.rejects(read(packedAs(deflateSync(new Uint8Array(24)))), /cannot decode gzip/);
  // A small object must not inflate past the chunk that its metadata declares.
  await assert.rejects(read(packedAs(gzipSync(new Uint8Array(1e6)))), /cannot decode gzip: more than the expected 24 bytes/);
  await assert.rejects(read({ ...small(), "f/c/0/0": new Uint8Array(1e5) }), /f\/c\/0\/0: more than the expected/);
  // The raster kernel passes the message on, and a failed read is tried again next time.
  const files = { ...small(), "f/c/0/0": 503 }, store = memory(files);
  const { band, pixels } = (await openZarr(STORE, { array: "f", fetch: store.fetch })).slab();
  const raster = await openRaster(band, pixels, assets), request = { frame: "WGS84", points: [[20,5]] };
  await assert.rejects(raster.points(request), error => /HTTP 503/.test(error.message ?? error));
  files["f/c/0/0"] = small()["f/c/0/0"];
  assert.deepEqual([...(await raster.points(request)).values], [2]);
});

test("the cache and the transfer stay within their budgets", async () => {
  const options = { array: "tas", cacheBytes: 2 * 240 };
  const store = await openZarr(origin + "months.zarr", options);
  const { pixels } = store.slab({ select: { time: 0 } });
  await pixels.readWindow({ x: 0, y: 0, width: 36, height: 19 });
  assert.equal(store.usage.cachedBytes, 480);
  log = [];
  await pixels.readWindow({ x: 0, y: 0, width: 1, height: 1 });
  assert.deepEqual(chunks(), ["0/0/0"], "an evicted chunk is read again");
  await assert.rejects(openZarr(origin + "months.zarr", { array: "tas", cacheBytes: 239 }),
    /tas: one chunk decodes to 240 bytes, above cacheBytes 239/);
  await assert.rejects(openZarr(origin + "months.zarr", { array: "tas", maxTransferBytes: 1000 }), /maxTransferBytes exceeded/);
  await assert.rejects(openZarr(origin + "months.zarr", { cacheBytes: 0 }), RangeError);
});

test("an abort cancels its own read and no one else's", async () => {
  const files = small(), signals = [];
  let release, started;
  const gate = new Promise(resolve => { release = resolve; });
  const begun = new Promise(resolve => { started = resolve; });
  const base = memory(files);
  const store = await openZarr(STORE, { array: "f", fetch: async (url, init) => {
    if (String(url).endsWith("f/c/0/0")) {
      signals.push(init.signal);
      started();
      await Promise.race([gate, new Promise((_, reject) => init.signal.addEventListener("abort",
        () => reject(init.signal.reason), { once: true }))]);
    }
    return base.fetch(url, init);
  } });
  const { band, pixels } = store.slab();
  const [one, two] = [new AbortController(), new AbortController()];
  const first = pixels.readWindow({ ...all, signal: one.signal });
  const second = pixels.readWindow({ ...all, signal: two.signal });
  await begun;
  one.abort();
  await assert.rejects(first, { name: "AbortError" });
  assert.equal(signals[0].aborted, false, "the second reader still needs the chunk");
  two.abort();
  await assert.rejects(second, { name: "AbortError" });
  assert.equal(signals[0].aborted, true);
  release();
  assert.deepEqual([...(await pixels.readWindow(all)).data], [1,2,3,4,5,6]);
  const raster = await openRaster(band, pixels, assets);
  await assert.rejects(raster.points({ frame: "WGS84", points: [[20,5]] }, { signal: one.signal }), { name: "AbortError" });
  await assert.rejects(openZarr(origin + "months.zarr", { array: "tas", signal: one.signal }), { name: "AbortError" });
});

test("a read cancelled while it decodes leaves the cache accounting intact", async () => {
  const little = { name: "bytes", configuration: { endian: "little" } };
  const files = small({ codecs: [little, { name: "slow" }] }), store = memory(files);
  const decodes = [];
  const array = await openZarr(STORE, { array: "f", fetch: store.fetch, codecs: {
    slow: data => new Promise(resolve => decodes.push(() => resolve(data))) } });
  const { pixels } = array.slab(), before = array.usage.cachedBytes;
  const decoding = async n => { while (decodes.length < n) await new Promise(resolve => setImmediate(resolve)); };
  const stop = new AbortController();
  const first = pixels.readWindow({ ...all, signal: stop.signal });
  await decoding(1);
  stop.abort();
  await assert.rejects(first, { name: "AbortError" });
  const second = pixels.readWindow(all);
  await decoding(2);
  decodes.forEach(finish => finish()); // The cancelled decode still completes.
  assert.deepEqual([...(await second).data], [1,2,3,4,5,6]);
  assert.equal(array.usage.cachedBytes, before + 24);
  const { requests } = array.usage;
  await pixels.readWindow(all);
  assert.equal(array.usage.requests, requests);
});

test("a decoder may return a view or a Node buffer", async () => {
  const values = Float32Array.of(1,2,3,4,5,6), codec = endian => ({ codecs: [
    { name: "bytes", configuration: { endian } }, { name: "custom" }] });
  const big = bytes(values.slice());
  for (let i = 0; i < 24; i += 4) big.subarray(i, i + 4).reverse();
  for (const [endian, stored] of [["little", bytes(values)], ["big", big]]) for (const offset of [0, 5]) {
    for (const wrap of [Buffer, Uint8Array]) {
      const pool = new ArrayBuffer(4096), kept = new Uint8Array(pool);
      const store = await open(small(codec(endian), "float32", new Float32Array(stored.slice().buffer)), {
        codecs: { custom: data => {
          kept.fill(0xaa).set(data, offset);
          return wrap === Buffer ? Buffer.from(pool, offset, 24) : new Uint8Array(pool, offset, 24);
        } } });
      const { pixels } = store.slab(), before = store.usage.cachedBytes;
      assert.deepEqual([...(await pixels.readWindow(all)).data], [1,2,3,4,5,6], `${wrap.name} ${endian} ${offset}`);
      assert.equal(store.usage.cachedBytes, before + 24, "only the chunk is kept, not the pool");
      assert.deepEqual(kept.slice(offset, offset + 24), stored, "the decoder's memory is not modified");
    }
  }
});

test("an array opened by its own address needs its transform", async () => {
  log = [];
  await assert.rejects(openZarr(origin + "months.zarr/tas"),
    /store root: its coordinate arrays lie outside this address.*array option.*affine/);
  assert.deepEqual(log, ["months.zarr/tas/zarr.json"]);
  const store = await openZarr(origin + "months.zarr/tas", { affine: expectedBand.affine });
  const { band, pixels } = store.slab({ select: { time: 0 } });
  assert.deepEqual(band, { ...expectedBand, source: origin + "months.zarr/tas" });
  const { data } = await pixels.readWindow({ x: 0, y: 0, width: 36, height: 19 });
  assert.deepEqual([...data], [...plane(0)]);
});

test("an undefined band field keeps the store's value", async () => {
  const store = await openZarr(origin + "months.zarr", { array: "tas" });
  const fields = ["source","layer","kind","frame","datum","units","pixel","scale","offset","noData"];
  const { band, pixels } = store.slab({ select: { time: 0 },
    band: { ...Object.fromEntries(fields.map(key => [key, undefined])), datum: "EGM96" } });
  assert.deepEqual(band, { ...expectedBand, source: origin + "months.zarr", datum: "EGM96" });
  const raster = await openRaster(band, pixels, assets);
  assert.deepEqual([...(await raster.points({ frame: "WGS84", points: [[50,50]] })).valid], [0]);
  // The store's other missing value stays masked too.
  const two = await open(small({ attributes: { _FillValue: 1, missing_value: 2 } }));
  const { data } = await two.slab({ band: { noData: undefined } }).pixels.readWindow(all);
  assert.deepEqual([...data], [1,NaN,3,4,5,6]);
});

test("a coordinate array's codec is refused under the coordinate's name", async () => {
  const files = small();
  files["lon/zarr.json"].codecs.push({ name: "lz4" });
  await assert.rejects(open(files), /^Error: lon: unsupported Zarr codec "lz4".*coordinates with gzip/);
});
