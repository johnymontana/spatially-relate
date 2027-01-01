import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFileSync, readdirSync } from "node:fs";
import { constants, deflateSync, zstdCompressSync } from "node:zlib";
import { openZarr } from "../zarr.js";
import { decodeZstd } from "../zstd.js";
import { decodeBlosc } from "../blosc.js";

const fixtures = new URL("../../fixtures/zarr/", import.meta.url);
const stored = path => new Uint8Array(readFileSync(new URL(path, fixtures)));
const MISSING = -32768;

// The first month of fixtures/zarr/make.py, so that expected values do not come from a decoder.
const packed = (row, col) => {
  const lat = (90 - 10 * row) * Math.PI / 180, lon = 10 * col * Math.PI / 180;
  if (row === 4 && col === 5) return MISSING;
  return Math.round(3000 * Math.cos(lat) ** 2 - 1500 + 400 * Math.cos(lat) * Math.cos(lon));
};
/** The bytes of a chunk of any size. What lies past the grid is fill. */
const chunk = (height, width) => new Uint8Array(Int16Array.from({ length: height * width }, (_, i) => {
  const row = Math.floor(i / width), col = i % width;
  return row < 19 && col < 36 ? packed(row, col) : MISSING;
}).buffer);
const plane = [...new Int16Array(chunk(19, 36).buffer)];

const from = files => async url => {
  const key = decodeURIComponent(new URL(url).pathname).slice(1);
  try { return new Response(files[key] ?? stored(key)); } catch { return new Response("", { status: 404 }); }
};
const open = (name, array, options, files = {}) =>
  openZarr("https://data.example/" + name, { array, fetch: from(files), ...options });
const all = { x: 0, y: 0, width: 36, height: 19 };

const inflate = async (bytes, limit) => {
  const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("deflate"));
  const out = new Uint8Array(await new Response(stream).arrayBuffer());
  if (out.length > limit) throw new RangeError("too long");
  return out;
};
const concat = (...parts) => Uint8Array.from(parts.flatMap(part => [...part]));
const u32 = n => Uint8Array.of(n, n >>> 8, n >>> 16, n >>> 24);
const frame = (data, params = {}) => new Uint8Array(zstdCompressSync(data, { params }));
const { ZSTD_c_checksumFlag: CHECKSUM, ZSTD_c_contentSizeFlag: SIZE, ZSTD_c_compressionLevel: LEVEL } = constants;

/** Repeatable numbers below n (mulberry32). */
function dice(seed) {
  return n => {
    seed = seed + 0x6d2b79f5 | 0;
    let t = Math.imul(seed ^ seed >>> 15, 1 | seed);
    t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t;
    return ((t ^ t >>> 14) >>> 0) % n;
  };
}
/** Bytes that exercise different parts of a compressor. */
function samples(n, roll) {
  const wave = new Uint8Array(Float32Array.from({ length: Math.ceil(n / 4) }, (_, i) =>
    Math.round(300 * Math.sin(i / 40) + roll(9)) / 10).buffer);
  return {
    wave: wave.slice(0, n), zeros: new Uint8Array(n), noise: Uint8Array.from({ length: n }, () => roll(256)),
    skewed: Uint8Array.from({ length: n }, () => Math.min(roll(40), roll(40), roll(40))),
    text: new TextEncoder().encode(Array.from({ length: n / 4 + 1 }, () => "north east south west ".split(" ")[roll(4)]).join(" ")).slice(0, n),
  };
}

test("every codec and option of the fixtures decodes to the values that were written", async () => {
  const written = { "codecs-v2.zarr": [], "codecs-v3.zarr": [] };
  for (const name of Object.keys(written)) {
    for (const entry of readdirSync(new URL(name + "/", fixtures), { withFileTypes: true })) {
      if (!entry.isDirectory() || ["lat", "lon"].includes(entry.name)) continue;
      const store = await open(name, entry.name);
      const { band, pixels } = store.slab();
      assert.deepEqual([band.affine, band.noData], [[10,0,0,0,-10,90], MISSING]);
      assert.deepEqual([...(await pixels.readWindow(all)).data], plane, `${name}/${entry.name}`);
      written[name].push(entry.name);
    }
  }
  assert.deepEqual([written["codecs-v2.zarr"].length, written["codecs-v3.zarr"].length], [17, 5]);
});

test("the Blosc fixtures cover each compressor, shuffle, split and block layout", async () => {
  const expected = chunk(250, 270), layouts = [];
  for (const [i, name] of ["blosclz", "lz4", "lz4hc", "zlib", "zstd"].entries()) {
    for (const [shuffle, bit] of [["none", 0], ["byte", 1], ["bit", 4]]) {
      const bytes = stored(`codecs-v2.zarr/blosc-${name}-${shuffle}/0.0`), view = new DataView(bytes.buffer);
      assert.equal(bytes[2] & 7, bit);
      assert.equal(bytes[2] >> 5, [0, 1, 1, 3, 4][i]);
      assert.equal(view.getUint32(8, true), name === "zstd" ? 65536 : 131072);
      layouts.push(bytes[2] >> 4 & 1);
      assert.deepEqual(await decodeBlosc(bytes, expected.length, inflate), expected);
    }
  }
  assert.deepEqual([...new Set(layouts)].sort(), [0, 1], "with and without the flag for unsplit blocks");
  const copied = stored("codecs-v3.zarr/blosc-copy/c/0/0");
  assert.ok(copied[2] & 2);
  assert.deepEqual(await decodeBlosc(copied, 1368, inflate), chunk(19, 36));
});

test("Blosc decodes elements of 4 and 8 bytes in either shuffle, split and whole", async () => {
  const layouts = [];
  for (const [size, Float] of [[4, Float32Array], [8, Float64Array]]) {
    const values = list => Float.from(list, n => n === MISSING ? n : n / 7);
    const expected = new Uint8Array(values(new Int16Array(chunk(250, 270).buffer)).buffer);
    for (const name of ["lz4-byte", "lz4-bit", "zstd-byte", "zstd-bit"]) {
      const path = `codecs-f${size}.zarr/blosc-${name}`, bytes = stored(path + "/0.0");
      assert.equal(bytes[3], size);
      assert.ok(new DataView(bytes.buffer).getUint32(8, true) < expected.length, "more than one block");
      layouts.push([size, bytes[2] & 7, bytes[2] >> 4 & 1].join());
      assert.equal(Buffer.compare(await decodeBlosc(bytes, expected.length, inflate), expected), 0, path);
      const { band, pixels } = (await open(`codecs-f${size}.zarr`, `blosc-${name}`)).slab();
      assert.equal(band.noData, MISSING);
      assert.deepEqual([...(await pixels.readWindow(all)).data], [...values(plane)], path);
    }
  }
  // Element size, shuffle flag and the flag for unsplit blocks.
  assert.deepEqual(layouts, ["4,1,0", "4,4,0", "4,1,1", "4,4,1", "8,1,0", "8,4,0", "8,1,1", "8,4,1"]);
});

test("decoders are loaded only for a store that needs them", () => {
  // A hook outside this process's module cache records every file that the reader imports.
  const script = `
    import { registerHooks } from "node:module";
    import { readFileSync } from "node:fs";
    const loaded = [];
    registerHooks({ load(url, context, next) { loaded.push(url.split("/").at(-1)); return next(url, context); } });
    const { openZarr } = await import(${JSON.stringify(new URL("../zarr.js", import.meta.url).href)});
    const root = new URL(${JSON.stringify(fixtures.href)});
    const fetch = async url => {
      try { return new Response(readFileSync(new URL(new URL(url).pathname.slice(1), root))); }
      catch { return new Response("", { status: 404 }); }
    };
    const read = async (store, array, select) => {
      const { pixels } = (await openZarr("https://data.example/" + store, { array, fetch })).slab({ select });
      await pixels.readWindow({ x: 0, y: 0, width: 36, height: 19 });
      return [...loaded];
    };
    console.log(JSON.stringify([await read("months.zarr", "tas", { time: 0 }), await read("plane-v2.zarr", "tas"),
      await read("codecs-v3.zarr", "zstd"), await read("codecs-v2.zarr", "blosc-lz4-byte")]));`;
  const out = execFileSync(process.execPath, ["--input-type=module", "--no-warnings", "-e", script], { encoding: "utf8" });
  assert.deepEqual(JSON.parse(out), [["zarr.js"], ["zarr.js"], ["zarr.js", "zstd.js"], ["zarr.js", "zstd.js", "blosc.js"]]);
});

test("Zstandard frames of every size and level round-trip", () => {
  const roll = dice(1);
  for (const size of [1, 2, 31, 32, 33, 255, 256, 257, 1000, 65791, 65792, 131072, 131073, 400001]) {
    for (const [name, data] of Object.entries(samples(size, roll))) {
      for (const [i, level] of (size > 1e5 ? [1, 12] : [-7, 1, 3, 9, 19]).entries()) {
        const flags = i + size & 3;
        const bytes = frame(data, { [LEVEL]: level, [CHECKSUM]: flags & 1, [SIZE]: flags >> 1 });
        assert.equal(Buffer.compare(decodeZstd(bytes, size), data), 0, `${name} ${size} level ${level} flags ${flags}`);
      }
    }
  }
});

test("Zstandard input may hold several frames and skippable ones", async () => {
  const data = samples(5000, dice(2)).wave;
  const [a, b, c] = [data.slice(0, 1800), data.slice(1800, 1801), data.slice(1801)];
  const skip = (n, kind) => concat(u32(0x184d2a50 + kind), u32(n), new Uint8Array(n).fill(0x28));
  const bytes = concat(skip(0, 0), frame(a, { [CHECKSUM]: 1 }), skip(300, 15), frame(b), frame(new Uint8Array(0)),
    frame(c, { [SIZE]: 0 }), skip(7, 3));
  assert.deepEqual(decodeZstd(bytes, 5000), data);
  assert.throws(() => decodeZstd(bytes, 4999), /^RangeError: more than the expected 4999 bytes$/);
  assert.throws(() => decodeZstd(skip(4, 1), 10), /no Zstandard frame/);
  assert.throws(() => decodeZstd(new Uint8Array(0), 10), /no Zstandard frame/);
  // A frame's entropy tables end with it. Nothing carries over to the next one or the next call.
  for (let i = 0; i < 3; i++) assert.deepEqual(decodeZstd(concat(frame(data), frame(data)), 10000), concat(data, data));
  const split = frame(chunk(19, 36), { [SIZE]: 0, [CHECKSUM]: 1 });
  const store = await open("codecs-v3.zarr", "zstd", {}, { "codecs-v3.zarr/zstd/c/0/0": concat(skip(5, 2), split) });
  assert.deepEqual([...(await store.slab().pixels.readWindow(all)).data], plane);
});

/** One unshuffled Blosc block around a stream that is already compressed. */
const blosc = (format, size, stream, { flags = 0x10, version = 2, variant = 1, typesize = 1, block = size } = {}) =>
  concat([version, variant, format << 5 | flags, typesize], u32(size), u32(block), u32(24 + stream.length), u32(20),
    u32(stream.length), stream);

test("long and distant matches of LZ4 and BloscLZ", async () => {
  const roll = dice(3), head = Uint8Array.from({ length: 9000 }, () => roll(256));
  // LZ4: a run of 9000 literals, then 600 bytes from 8999 back, a run of one byte and five literals.
  const long = n => [...Array(Math.floor(n / 255)).fill(255), n % 255];
  const lz4 = concat([0xff], long(9000 - 15), head, [8999 & 255, 8999 >> 8], long(600 - 19),
    [0x0f, 1, 0], long(300 - 19), [0x50], [1, 2, 3, 4, 5]);
  const expected = concat(head, head.slice(1, 601), new Uint8Array(300).fill(head[600]), [1, 2, 3, 4, 5]);
  assert.deepEqual(await decodeBlosc(blosc(1, expected.length, lz4), expected.length, inflate), expected);
  // BloscLZ: literals in runs of up to 32, then a short match, a long one and one beyond 8191 back.
  const runs = [];
  for (let i = 0; i < head.length; i += 32) {
    const part = head.subarray(i, i + 32);
    runs.push([part.length - 1], part);
  }
  const lz = concat(...runs, [2 << 5 | 1, 10], [7 << 5, 255, 20, 0], [7 << 5 | 31, 3, 255, 200 >> 8, 200], [1, 8, 9]);
  const out = [...head];
  const match = (length, distance) => { for (let i = 0; i < length; i++) out.push(out[out.length - distance]); };
  match(4, 256 + 10 + 1);
  match(9 + 255 + 20, 1);
  match(9 + 3, 200 + 8192);
  out.push(8, 9);
  assert.deepEqual([...await decodeBlosc(blosc(0, out.length, lz), out.length, inflate)], out);
});

test("declared sizes are refused before anything is allocated", async () => {
  const Native = globalThis.Uint8Array, sizes = [];
  // Count the allocations that the decoders make while they refuse a frame.
  globalThis.Uint8Array = new Proxy(Native, { construct(target, args) {
    if (typeof args[0] === "number") sizes.push(args[0]);
    return Reflect.construct(target, args);
  } });
  try {
    const single = bytes => Native.of(0x28, 0xb5, 0x2f, 0xfd, 0xe0, ...bytes, 1, 0, 0);
    for (const claim of [[1,4,0,0,0,0,0,0], [0,0,0,0,1,0,0,0], [255,255,255,255,255,255,255,255]]) {
      assert.throws(() => decodeZstd(single(claim), 1024), /^RangeError: more than the expected 1024 bytes$/);
    }
    const header = (total, block) => concat([2, 1, 0x20, 4], u32(total), u32(block), u32(20), u32(16));
    for (const total of [1025, 0x7fffffff, 0xffffffff]) {
      await assert.rejects(decodeBlosc(header(total, 1024), 1024, inflate), /^RangeError: more than the expected 1024 bytes$/);
    }
    await assert.rejects(decodeBlosc(header(1024, 0xffffffff), 1024, inflate), /corrupt header/);
    await assert.rejects(decodeBlosc(header(1024, 1), 1024, inflate), /corrupt header/);
    await assert.rejects(decodeBlosc(header(1024, 0), 1024, inflate), /corrupt header/);
    assert.ok(sizes.every(n => n < 64), `allocated ${sizes}`);
    decodeZstd(stored("codecs-v3.zarr/zstd/c/0/0"), 1368);
    assert.ok(sizes.includes(1368), "the count does see the output of a good frame");
  } finally {
    globalThis.Uint8Array = Native;
  }
});

test("output stops at the expected size when a frame does not declare it", async () => {
  const zeros = new Uint8Array(1e6), noise = samples(2000, dice(4)).noise;
  for (const data of [zeros, noise, samples(3000, dice(5)).wave]) {
    for (const limit of [1, 100, data.length - 1]) {
      assert.throws(() => decodeZstd(frame(data, { [SIZE]: 0 }), limit), { name: "RangeError", message: `more than the expected ${limit} bytes` });
    }
  }
  // A block may not grow past its own size either, whatever its neighbours leave free.
  for (const [format, stream] of [[1, [0x1f, 7, 1, 0, 255, 255, 0, 0x10, 7]], [0, [0, 7, 7 << 5, 255, 255, 0, 0, 0, 7]],
    [3, deflateSync(zeros)], [4, frame(zeros, { [SIZE]: 0 })]]) {
    await assert.rejects(decodeBlosc(blosc(format, 64, Uint8Array.from(stream)), 64, inflate), /more than|too long/, String(format));
  }
  const bomb = { "codecs-v3.zarr/zstd/c/0/0": frame(zeros, { [SIZE]: 0 }) };
  await assert.rejects((await open("codecs-v3.zarr", "zstd", {}, bomb)).slab().pixels.readWindow(all),
    /^Error: zstd\/c\/0\/0: cannot decode zstd: more than the expected 1368 bytes$/);
});

test("Blosc blocks may not share bytes, so a frame costs no more than its size", async () => {
  // Blocks of `size` bytes whose offsets are given relative to the first byte after the table.
  const frameOf = (format, size, offsets, body) => concat([2, 1, format << 5 | 0x10, 1], u32(size * offsets.length),
    u32(size), u32(16 + 4 * offsets.length + body.length), ...offsets.map(at => u32(16 + 4 * offsets.length + at)), body);
  const stream = bytes => concat(u32(bytes.length), bytes), sevens = new Uint8Array(64).fill(7);
  const shared = /^Error: blocks share the same bytes$/;
  for (const [format, bytes] of [[0, [0, 7, 6 << 5, 0, 7 << 5, 45, 0, 0, 7]], [1, [0x1f, 7, 1, 0, 39, 0x50, 7, 7, 7, 7, 7]],
    [3, deflateSync(sevens)], [4, frame(sevens)], [1, sevens]]) {
    const one = stream(Uint8Array.from(bytes)), good = frameOf(format, 64, [0, one.length], concat(one, one));
    assert.deepEqual(await decodeBlosc(good, 128, inflate), concat(sevens, sevens), String(format));
    await assert.rejects(decodeBlosc(frameOf(format, 64, [0, 0], one), 128, inflate), shared, String(format));
  }
  // Every block names one long stream of empty frames. The decoding time used to grow with the square of the size.
  const total = 135000, blocks = total / 8, skip = concat(u32(0x184d2a50), u32(0));
  const body = new Uint8Array(8 * Math.floor((total - 4 * blocks) / 8) - 64);
  for (let at = 0; at < body.length; at += 8) body.set(skip, at);
  const hostile = frameOf(4, 8, Array(blocks).fill(0), stream(concat(body, frame(new Uint8Array(8)))));
  assert.ok(hostile.length < total, "the reader accepts an object of this size");
  const store = await open("codecs-v2.zarr", "blosc-zstd-none", {}, { "codecs-v2.zarr/blosc-zstd-none/0.0": hostile });
  await assert.rejects(store.slab().pixels.readWindow(all),
    /^Error: blosc-zstd-none\/0\.0: cannot decode blosc: blocks share the same bytes$/);
});

/** Data as c-blosc stores it for snappy when it does not shrink: a plain copy after the header. */
const copied = data => concat([2, 1, 0x53, 2], u32(data.length), u32(data.length), u32(16 + data.length), data);

test("a plain copy is read whatever compressor its header names", async () => {
  const data = Uint8Array.from({ length: 24 }, (_, i) => 7 * i);
  assert.deepEqual([...await decodeBlosc(copied(data), 24, inflate)], [...data]);
  // The metadata names lz4. Under snappy the array would not open, which zarr.test.js checks.
  const store = await open("codecs-v2.zarr", "blosc-lz4-byte", {}, { "codecs-v2.zarr/blosc-lz4-byte/0.0": copied(chunk(250, 270)) });
  assert.deepEqual([...(await store.slab().pixels.readWindow(all)).data], plane);
});

test("what the decoders cannot read is named", async () => {
  const reject = (bytes, message) => assert.rejects(decodeBlosc(bytes, 64, inflate), message);
  await reject(blosc(2, 64, new Uint8Array(4)), /^Error: unsupported Blosc compressor snappy$/);
  await reject(blosc(6, 64, new Uint8Array(4)), /unsupported Blosc compressor number 6/);
  for (const version of [3, 4, 5, 6]) {
    await reject(blosc(1, 64, new Uint8Array(4), { version }), RegExp(`^Error: unsupported Blosc 2 chunk \\(format version ${version}\\)$`));
  }
  for (const version of [0, 1, 7]) {
    await reject(blosc(1, 64, new Uint8Array(4), { version }), RegExp(`^Error: unsupported Blosc format version ${version}$`));
  }
  await reject(blosc(1, 64, new Uint8Array(4), { variant: 2 }), /unsupported lz4 format version 2 in Blosc/);
  await reject(blosc(1, 64, new Uint8Array(4), { flags: 0x18 }), /reserved header flag/);
  await reject(blosc(1, 64, new Uint8Array(4), { typesize: 0 }), /corrupt header/);
  await reject(blosc(1, 64, new Uint8Array(4)).subarray(0, 27), /frame holds 27 bytes, not the 28 it declares/);
  await reject(blosc(1, 64, Uint8Array.of(0x10, 7, 2, 0)), /a match reaches outside the block/);
  await reject(blosc(1, 64, Uint8Array.of(0x10, 7, 0, 0)), /a match reaches outside the block/);
  await reject(blosc(1, 64, Uint8Array.of(0x20, 7, 7)), /a block decodes to 2 bytes, not 64/);
  const magic = [0x28, 0xb5, 0x2f, 0xfd];
  assert.throws(() => decodeZstd(Uint8Array.of(...magic, 0x21, 9, 4, 1, 0, 0), 64), /needs the Zstandard dictionary 9/);
  assert.throws(() => decodeZstd(Uint8Array.of(...magic, 0x28, 4), 64), /reserved frame header bit/);
  assert.throws(() => decodeZstd(Uint8Array.of(...magic, 0x20, 4, 7, 0, 0), 64), /corrupt block header/);
  assert.throws(() => decodeZstd(Uint8Array.of(0x27, 0xb5, 0x2f, 0xfd, 0, 0), 64), /not a Zstandard frame/);
  assert.throws(() => decodeZstd(Uint8Array.of(...magic, 0x20, 5, 0x21, 0, 0, 1, 2, 3, 4), 64), /frame holds 4 bytes, not the 5 it declares/);
  const data = samples(900, dice(6)).wave, sealed = frame(data, { [CHECKSUM]: 1 });
  sealed[sealed.length - 1] ^= 1;
  assert.throws(() => decodeZstd(sealed, 900), /checksum does not match/);
  // The metadata names lz4. The chunk's header decides.
  for (const [at, value, message] of [[2, 0x50, "unsupported Blosc compressor snappy"],
    [0, 5, "unsupported Blosc 2 chunk (format version 5)"]]) {
    const files = { "codecs-v2.zarr/blosc-lz4-byte/0.0": stored("codecs-v2.zarr/blosc-lz4-byte/0.0").with(at, value) };
    await assert.rejects((await open("codecs-v2.zarr", "blosc-lz4-byte", {}, files)).slab().pixels.readWindow(all),
      { message: `blosc-lz4-byte/0.0: cannot decode blosc: ${message}` });
  }
});

test("damaged frames fail cleanly", async () => {
  const roll = dice(7), sources = [];
  for (const path of ["zstd", "zstd-checksum", ...["blosclz","lz4","lz4hc","zlib","zstd"].flatMap(name =>
    ["none","byte","bit"].map(shuffle => `blosc-${name}-${shuffle}`))]) {
    sources.push([path.startsWith("zstd"), stored(`codecs-v2.zarr/${path}/0.0`), 135000]);
  }
  for (const data of Object.values(samples(3000, roll))) sources.push([true, frame(data, { [SIZE]: 0 }), 3000]);
  const outcomes = { refused: 0, decoded: 0 };
  const attempt = async (zstd, bytes, limit, mustFail) => {
    let out;
    try {
      out = zstd ? decodeZstd(bytes, limit) : await decodeBlosc(bytes, limit, inflate);
    } catch (error) {
      // An engine error, such as reading a property of undefined, would be a bug. Only the
      // platform's own zlib reports a TypeError.
      assert.ok(error.constructor === Error || error instanceof RangeError && /expected|too long/.test(error.message) ||
        !zstd && bytes[2] >> 5 === 3 && error instanceof TypeError, error.stack);
      assert.ok(error.message || error instanceof TypeError);
      outcomes.refused++;
      return;
    }
    assert.ok(!mustFail && out.length <= limit);
    outcomes.decoded++;
  };
  for (const [zstd, bytes, limit] of sources) {
    // Every prefix near the headers, and a sample of the others. None is a whole frame.
    for (let n = 1; n < bytes.length; n += n < 64 ? 1 : 1 + roll(bytes.length / 8)) {
      await attempt(zstd, bytes.slice(0, n), limit, true);
    }
    for (let i = 0; i < 150; i++) {
      const copy = bytes.slice();
      if (i % 3 === 0) copy[roll(copy.length)] ^= 1 << roll(8);
      else if (i % 3 === 1) copy[roll(Math.min(48, copy.length))] = roll(256);
      else for (let j = 0; j < 4; j++) copy[roll(copy.length)] = roll(256);
      await attempt(zstd, copy, limit);
    }
    // Plausible headers in front of noise.
    for (let i = 0; i < 50; i++) {
      const copy = bytes.slice();
      for (let j = zstd ? 6 : 20; j < copy.length; j++) copy[j] = roll(256);
      await attempt(zstd, copy, limit);
    }
  }
  assert.ok(outcomes.refused > 3000 && outcomes.decoded > 100, JSON.stringify(outcomes));
});

test("a caller's decoder still takes precedence", async () => {
  const seen = [];
  const store = await open("codecs-v3.zarr", "zstd-checksum", { codecs: { zstd: (bytes, configuration) => {
    seen.push(configuration);
    return decodeZstd(bytes, 1368);
  } } });
  assert.deepEqual([...(await store.slab().pixels.readWindow(all)).data], plane);
  assert.deepEqual(seen.at(-1), { level: 19, checksum: true });
});

test("a cancelled read stops between the streams of a chunk and is not cached", async () => {
  const store = await open("codecs-v2.zarr", "blosc-zlib-byte"), { pixels } = store.slab();
  const before = store.usage.cachedBytes, Native = globalThis.DecompressionStream;
  let started = 0, stop = new AbortController();
  // Cancel from inside the chunk's first zlib stream, and count those that start.
  globalThis.DecompressionStream = class extends Native {
    constructor(format) { super(format); started++; stop?.abort(); }
  };
  try {
    await assert.rejects(pixels.readWindow({ ...all, signal: stop.signal }), { name: "AbortError" });
    await new Promise(resolve => setTimeout(resolve, 100)); // Time for a decoder that failed to stop.
    assert.equal(started, 1);
    assert.equal(store.usage.cachedBytes, before);
    stop = null;
    assert.deepEqual([...(await pixels.readWindow(all)).data], plane);
    assert.equal(started, 1 + 3, "the chunk holds three streams");
  } finally {
    globalThis.DecompressionStream = Native;
  }
  assert.equal(store.usage.cachedBytes, before + 135000);
  await assert.rejects(open("codecs-v2.zarr", "blosc-lz4-byte", { cacheBytes: 134999 }), /one chunk decodes to 135000 bytes/);
});
