// Optional entry point. Read one array of a Zarr store over HTTP as the band and
// tile reader that openRaster takes. It loads no WASM and needs no dependency. The
// zstd and blosc decoders are separate files that only a store using them requests.
const MiB = 1024 * 1024;
const METADATA_LIMIT = 4 * MiB;
const CONCURRENCY = 6;
const TYPES = {
  int8: Int8Array, int16: Int16Array, int32: Int32Array, int64: BigInt64Array,
  uint8: Uint8Array, uint16: Uint16Array, uint32: Uint32Array, uint64: BigUint64Array,
  float32: Float32Array, float64: Float64Array,
};
const BAND_KEYS = ["source", "layer", "kind", "frame", "datum", "units", "pixel", "scale", "offset", "noData"];
const LITTLE = new Uint8Array(Uint16Array.of(1).buffer)[0] === 1;

const count = n => Number.isSafeInteger(n) && n > 0;
const product = list => list.reduce((a, b) => a * b, 1);
const join = (path, name) => path ? path + "/" + name : name;
const within = (type, value) => type === "float32" ? Math.fround(value) : value;

/** Read a stream into one array, and stop at the limit instead of buffering past it. */
async function collect(stream, limit, received) {
  const parts = [];
  let length = 0;
  const reader = stream?.getReader();
  try {
    while (reader) {
      const { done, value } = await reader.read();
      if (done) break;
      received?.(value.length);
      length += value.length;
      if (length > limit) throw new RangeError(`more than the expected ${limit} bytes`);
      parts.push(value);
    }
  } catch (error) {
    await reader.cancel().catch(() => {});
    throw error;
  }
  const out = new Uint8Array(length);
  let at = 0;
  for (const part of parts) { out.set(part, at); at += part.length; }
  return out;
}

const inflate = (bytes, format, limit) =>
  collect(new Blob([bytes]).stream().pipeThrough(new DecompressionStream(format)), limit);

/** Decoders by codec name. Each returns at most `limit` bytes or throws. The platform has gzip
 * and zlib. The others are files of this package, loaded when a store first needs them. */
const DECODERS = {
  gzip: (bytes, limit) => inflate(bytes, "gzip", limit),
  zlib: (bytes, limit) => inflate(bytes, "deflate", limit),
  zstd: async (bytes, limit) => (await import("./zstd.js")).decodeZstd(bytes, limit),
  blosc: async (bytes, limit, signal) => (await import("./blosc.js")).decodeBlosc(bytes, limit, (part, size) => {
    signal.throwIfAborted();
    return inflate(part, "deflate", size);
  }),
};

/** Zarr writers in Python may leave bare NaN and Infinity tokens in attributes. */
function parse(key, bytes) {
  const text = new TextDecoder().decode(bytes)
    .replace(/"(?:[^"\\]|\\.)*"|-?\b(?:NaN|Infinity)\b/g, s => s[0] === '"' ? s : `"${s}"`);
  let value;
  try { value = JSON.parse(text); } catch { /* reported below */ }
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw Error(`${key}: expected a JSON object`);
  }
  return value;
}

/** A fill or mask value: a number, a named nonfinite value, the bits of a float in
 * hexadecimal (Zarr v3) or the base64 float64 that xarray writes as an attribute. */
function scalar(value, type, where) {
  if (Array.isArray(value) && value.length === 1) [value] = value;
  if (typeof value === "number") return within(type, value);
  if (["NaN", "Infinity", "-Infinity"].includes(value)) return Number(value);
  if (typeof value === "string" && type.startsWith("float")) {
    const view = new DataView(new ArrayBuffer(8));
    if (type === "float32" && /^0x[0-9a-f]{8}$/i.test(value)) {
      view.setUint32(0, Number(value));
      return view.getFloat32(0);
    }
    if (type === "float64" && /^0x[0-9a-f]{16}$/i.test(value)) {
      view.setBigUint64(0, BigInt(value));
      return view.getFloat64(0);
    }
    if (/^[A-Za-z0-9+/]{11}=$/.test(value)) {
      [...atob(value)].forEach((c, i) => view.setUint8(i, c.charCodeAt(0)));
      return within(type, view.getFloat64(0, true));
    }
  }
  throw Error(`${where}: unsupported value ${JSON.stringify(value)} for ${type}`);
}

/** A numeric CF attribute, or the default when it is absent. */
function numeric(attributes, name, fallback, path) {
  const value = attributes[name] ?? fallback;
  const number = Array.isArray(value) && value.length === 1 ? value[0] : value;
  if (!Number.isFinite(number)) throw Error(`${path}: ${name} is not a finite number`);
  return number;
}

const V3_FIELDS = new Set(["zarr_format", "node_type", "shape", "data_type", "chunk_grid", "chunk_key_encoding",
  "fill_value", "codecs", "attributes", "dimension_names", "storage_transformers"]);

function version3(path, meta) {
  const fail = text => { throw Error(`${path || "store root"}: ${text}`); };
  if (meta.zarr_format !== 3) fail(`zarr_format ${meta.zarr_format} in zarr.json is not supported`);
  if (meta.node_type !== "array") fail("is a Zarr group. Name one of its arrays in the array option");
  for (const [key, value] of Object.entries(meta)) {
    if (!V3_FIELDS.has(key) && value?.must_understand !== false) fail(`unsupported Zarr metadata field "${key}"`);
  }
  if (meta.storage_transformers?.length) fail("storage transformers are not supported");
  if (meta.chunk_grid?.name !== "regular") fail(`unsupported chunk grid "${meta.chunk_grid?.name}"`);
  const { name: encoding = meta.chunk_key_encoding, configuration } = meta.chunk_key_encoding ?? {};
  if (encoding !== "default" && encoding !== "v2") fail(`unsupported chunk key encoding "${encoding}"`);
  const separator = configuration?.separator ?? (encoding === "v2" ? "." : "/");
  const type = meta.data_type?.name ?? meta.data_type;
  return {
    path, version: 3, type, shape: meta.shape, chunks: meta.chunk_grid.configuration?.chunk_shape,
    fill: meta.fill_value, attributes: meta.attributes ?? {}, names: meta.dimension_names,
    codecs: (meta.codecs ?? []).map(c => typeof c === "string" ? { name: c } : c),
    key: index => (encoding === "v2" ? index : ["c", ...index]).join(separator),
  };
}

function version2(path, meta, attributes) {
  const fail = text => { throw Error(`${path || "store root"}: ${text}`); };
  if (meta.zarr_format !== 2) fail(`zarr_format ${meta.zarr_format} in .zarray is not supported`);
  const [, order, letter, width] = /^([<>|])([fiu])([1248])$/.exec(meta.dtype) ?? [];
  const type = letter && { f: "float", i: "int", u: "uint" }[letter] + 8 * width;
  if (meta.order !== "C" && meta.shape?.length > 1) fail(`unsupported Zarr memory order "${meta.order}"`);
  // Zarr v2 lists the steps outside the codec pipeline. Put them in version 3's order.
  const steps = [...meta.filters ?? [], ...meta.compressor ? [meta.compressor] : []];
  return {
    path, version: 2, type: type ?? meta.dtype, shape: meta.shape, chunks: meta.chunks,
    fill: meta.fill_value, attributes, names: attributes._ARRAY_DIMENSIONS,
    codecs: [{ name: "bytes", configuration: { endian: order === ">" ? "big" : "little" } },
      ...steps.map(({ id, ...configuration }) => ({ name: id, configuration }))],
    key: index => index.join(meta.dimension_separator ?? "."),
  };
}

/** Check everything a chunk read relies on before the first one is requested. */
function checked(array, codecs, cacheBytes) {
  const where = array.path || "store root";
  const { shape, chunks, type, names } = array;
  if (!Object.hasOwn(TYPES, type)) {
    throw Error(`${where}: unsupported Zarr data type ${JSON.stringify(type)}`);
  }
  if (!Array.isArray(shape) || !shape.every(count) || !Array.isArray(chunks) ||
      chunks.length !== shape.length || !chunks.every(count)) {
    throw Error(`${where}: expected a positive size and chunk size for each dimension`);
  }
  const [first, ...rest] = array.codecs;
  const unsupported = [first, ...rest].find((codec, i) => i === 0 ? codec?.name !== "bytes" :
    !Object.hasOwn(codecs, codec?.name) && !Object.hasOwn(DECODERS, codec?.name));
  if (unsupported || !first) {
    throw Error(`${where}: unsupported Zarr codec "${unsupported?.name}". This reader decodes bytes, gzip, ` +
      "zlib, zstd and blosc. Supply a decoder for another compressor in the codecs option, or store the array " +
      "and its coordinates with gzip");
  }
  // blosc.js refuses a chunk compressed with it, but only once transferred. It reads the chunks
  // that Blosc stored as plain copies, and the metadata cannot tell which those are.
  if (!Object.hasOwn(codecs, "blosc") && rest.some(c => c?.name === "blosc" && c.configuration?.cname === "snappy")) {
    throw Error(`${where}: unsupported Blosc compressor "snappy". Supply a blosc decoder in the codecs option, ` +
      "or store the array with another compressor");
  }
  const width = TYPES[type].BYTES_PER_ELEMENT, endian = first.configuration?.endian;
  if (width > 1 && endian !== "little" && endian !== "big") throw Error(`${where}: missing byte order`);
  const bytes = product(chunks) * width;
  if (bytes > cacheBytes) {
    throw new RangeError(`${where}: one chunk decodes to ${bytes} bytes, above cacheBytes ${cacheBytes}`);
  }
  if (names != null && (!Array.isArray(names) || names.length !== shape.length)) {
    throw Error(`${where}: expected one dimension name per dimension`);
  }
  // A null fill value (Zarr v2) leaves unwritten chunks undefined: read them as missing.
  const fill = array.fill == null ? NaN : scalar(array.fill, type, `${where}: fill_value`);
  const strides = chunks.map((_, d) => product(chunks.slice(d + 1)));
  return { ...array, codecs: rest, fill, bytes, strides, swap: width > 1 && (endian === "little") !== LITTLE };
}

/** The start and step of an evenly spaced coordinate. */
function spacing(values, name) {
  const last = values.length - 1, [start] = values;
  if (last < 1) throw Error(`${name}: one value has no spacing. Supply the affine option`);
  const step = (values[last] - start) / last;
  const reach = values.reduce((max, v) => Math.max(max, Math.abs(v)), 0);
  // A thousandth of a cell, or the rounding of coordinates kept in single precision.
  const tolerance = Math.max(Math.abs(step) / 1000, reach * 2 ** -23);
  const i = values.findIndex((v, i) => !(Math.abs(v - start - i * step) <= tolerance));
  if (!step || i >= 0) {
    throw Error(`${name}: not evenly spaced${i >= 0 ? ` at index ${i}` : ""}. Only regular ` +
      "longitude/latitude grids are supported, so regrid the array first");
  }
  return [start, step];
}

/** Wait for a shared read. It is cancelled only once nobody is waiting for it. */
function wait(job, signal) {
  job.waiting++;
  return new Promise((resolve, reject) => {
    const leave = () => {
      if (--job.waiting === 0) job.cancel(signal.reason);
      reject(signal.reason);
    };
    if (signal?.aborted) return leave();
    signal?.addEventListener("abort", leave, { once: true });
    job.promise.then(resolve, reject).finally(() => signal?.removeEventListener("abort", leave));
  });
}

export async function openZarr(store, { array: name = "", version, dimensions, x, y, affine, resolve, verify,
  fetch: request = globalThis.fetch, codecs = {}, cacheBytes = 64 * MiB, maxTransferBytes = Infinity,
  signal } = {}) {
  if (!count(cacheBytes) || !(maxTransferBytes > 0)) throw new RangeError("Invalid Zarr byte limits");
  if (![undefined, 2, 3].includes(version)) throw new RangeError("Expected Zarr version 2 or 3");
  if (affine && (affine.length !== 6 || !affine.every(Number.isFinite))) throw new RangeError("Invalid affine");
  const base = new URL(store, globalThis.location?.href);
  const cache = new Map(), pending = new Map();
  const usage = { requests: 0, storedBytes: 0, missingChunks: 0, cachedBytes: 0 };

  function locate(key) {
    const url = new URL(base);
    url.pathname = base.pathname.replace(/\/+$/, "") + "/" + key.split("/").map(encodeURIComponent).join("/");
    return url;
  }

  /** The stored bytes of one key, or null when the store has no such object. */
  async function get(key, limit, signal) {
    signal?.throwIfAborted();
    const target = resolve ? await resolve(key) : locate(key);
    let bytes = null;
    if (target != null) {
      usage.requests++;
      try {
        const response = await request(target, { credentials: "omit", signal });
        if (response.ok) {
          bytes = await collect(response.body, limit, n => {
            usage.storedBytes += n;
            if (usage.storedBytes > maxTransferBytes) throw new RangeError("maxTransferBytes exceeded");
          });
        } else {
          await response.body?.cancel();
          if (response.status !== 404) throw Error("HTTP " + response.status);
        }
      } catch (cause) {
        signal?.throwIfAborted();
        throw Error(`${key}: ${cause.message}`, { cause });
      }
    }
    if (verify && await verify(key, bytes) === false) throw Error(`${key}: failed verification`);
    signal?.throwIfAborted();
    return bytes;
  }

  async function describe(path) {
    if (path.split("/").some(part => part === "." || part === "..")) throw Error(`Invalid array path "${path}"`);
    const json = async file => {
      const key = join(path, file), bytes = await get(key, METADATA_LIMIT, signal);
      return bytes && parse(key, bytes);
    };
    let meta = version === 2 ? null : await json("zarr.json");
    if (meta) return checked(version3(path, meta), codecs, cacheBytes);
    meta = version === 3 ? null : await json(".zarray");
    if (meta) return checked(version2(path, meta, await json(".zattrs") ?? {}), codecs, cacheBytes);
    throw Error(`No Zarr array at "${path || base.pathname}"`);
  }

  async function load(array, key, signal) {
    // Compression can expand incompressible data slightly. Nothing valid is much larger.
    const slack = array.bytes + Math.ceil(array.bytes / 64) + 4096;
    let bytes = await get(key, slack, signal);
    if (!bytes) {
      usage.missingChunks++;
      return null;
    }
    for (let i = array.codecs.length - 1; i >= 0; i--) {
      const { name, configuration } = array.codecs[i];
      try {
        bytes = Object.hasOwn(codecs, name) ? await codecs[name](bytes, configuration ?? {})
          : await DECODERS[name](bytes, i ? slack : array.bytes, signal);
      } catch (cause) {
        throw Error(`${key}: cannot decode ${name}: ${cause.message || "corrupt data"}`, { cause });
      }
    }
    if (!(bytes instanceof Uint8Array) || bytes.length !== array.bytes) {
      throw Error(`${key}: decoded to ${bytes?.length} bytes, expected ${array.bytes}`);
    }
    // Typed arrays need alignment, and the cache should not keep a larger buffer alive.
    // Not slice(): a decoder may return a Node Buffer, whose slice is a view.
    if (bytes.length !== bytes.buffer.byteLength || array.swap) bytes = new Uint8Array(bytes);
    const Type = TYPES[array.type];
    if (array.swap) {
      for (let i = 0; i < bytes.length; i += Type.BYTES_PER_ELEMENT) {
        bytes.subarray(i, i + Type.BYTES_PER_ELEMENT).reverse();
      }
    }
    return new Type(bytes.buffer);
  }

  /** One decoded chunk, or null where the store holds none. */
  function chunk(array, index, signal) {
    const key = join(array.path, array.key(index)), held = cache.get(key);
    if (held) {
      cache.delete(key);
      cache.set(key, held);
      return held.data;
    }
    let job = pending.get(key);
    if (!job) {
      const controller = new AbortController();
      const done = () => { if (pending.get(key) === job) pending.delete(key); };
      job = { waiting: 0, cancel: reason => { done(); controller.abort(reason); } };
      job.promise = load(array, key, controller.signal).then(data => {
        // A cancelled read can still finish decoding. By then another may have taken its place.
        if (pending.get(key) !== job) return data;
        const size = data?.byteLength ?? 64;
        for (const [oldest, entry] of cache) {
          if (usage.cachedBytes + size <= cacheBytes) break;
          cache.delete(oldest);
          usage.cachedBytes -= entry.size;
        }
        cache.set(key, { data, size });
        usage.cachedBytes += size;
        return data;
      }).finally(done);
      job.promise.catch(() => {}); // Each waiter reports it. All of them may have left.
      pending.set(key, job);
    }
    return wait(job, signal);
  }

  async function coordinate(name, length, direction) {
    const path = join(array.path.split("/").slice(0, -1).join("/"), name);
    const axis = await describe(path);
    if (axis.shape.length !== 1 || axis.shape[0] !== length) {
      throw Error(`${path}: expected a one-dimensional coordinate of ${length} values`);
    }
    const { units } = axis.attributes;
    if (units != null && !RegExp(`^degrees?(_?${direction[0]}(${direction.slice(1)})?)?$`, "i").test(units)) {
      throw Error(`${path}: expected degrees ${direction}, found units ${JSON.stringify(units)}`);
    }
    const scale = numeric(axis.attributes, "scale_factor", 1, path);
    const offset = numeric(axis.attributes, "add_offset", 0, path);
    const values = [];
    for (let i = 0; values.length < length; i++) {
      const data = await chunk(axis, [i], signal);
      for (let j = 0; j < axis.chunks[0] && values.length < length; j++) {
        values.push(Number(data ? data[j] : axis.fill) * scale + offset);
      }
    }
    return spacing(values, path);
  }

  const array = await describe(name.split("/").filter(Boolean).join("/"));
  version = array.version;
  const where = array.path || "store root", { shape, chunks, strides, attributes } = array;
  const names = dimensions ?? array.names;
  if (!Array.isArray(names) || names.length !== shape.length || new Set(names).size !== names.length ||
      !names.every(n => typeof n === "string" && n)) {
    throw Error(`${where}: the store does not name its ${shape.length} dimensions. Supply the dimensions option`);
  }
  const col = names.findIndex(n => x ? n === x : /^(lon|longitude)$/i.test(n));
  const row = names.findIndex(n => y ? n === y : /^(lat|latitude)$/i.test(n));
  if (col < 0 || row < 0 || col === row) {
    throw Error(`${where}: no regular longitude and latitude among dimensions ${names.join(", ")}. ` +
      "Name them in the x and y options");
  }
  if (!affine) {
    if (!array.path) {
      throw Error(`${where}: its coordinate arrays lie outside this address. Open the enclosing store and ` +
        "name the array in the array option, or supply the affine option");
    }
    const [[c, a], [f, e]] = await Promise.all([
      coordinate(names[col], shape[col], "east"), coordinate(names[row], shape[row], "north")]);
    affine = [a, 0, c, 0, e, f];
  }
  if (String(attributes._Unsigned).toLowerCase() === "true" && array.type.startsWith("int")) {
    throw Error(`${where}: _Unsigned integers are not supported`);
  }
  // CF attributes name the missing values. As in xarray, a Zarr v2 fill value is one too,
  // while a Zarr v3 fill value is only the content of an unwritten chunk.
  const masks = ["_FillValue", "missing_value"].flatMap(key => attributes[key] == null ? [] :
    scalar(attributes[key], array.type, `${where}: ${key}`));
  if (array.version === 2) masks.push(array.fill);

  const derived = {
    source: base.origin === "null" ? base.protocol + base.pathname : base.origin + base.pathname,
    layer: array.path || base.pathname.split("/").filter(Boolean).at(-1) || "array",
    kind: "continuous", frame: "WGS84", datum: "unknown", pixel: "center",
    units: typeof attributes.units === "string" && attributes.units.trim() || "unknown",
    scale: numeric(attributes, "scale_factor", 1, where), offset: numeric(attributes, "add_offset", 0, where),
    noData: masks.find(Number.isFinite) ?? null,
  };

  function slab({ select = {}, band: fields = {} } = {}) {
    const override = Object.fromEntries(Object.entries(fields).filter(([, value]) => value !== undefined));
    for (const key of Object.keys(override)) {
      if (!BAND_KEYS.includes(key)) throw Error(`Band field "${key}" comes from the store`);
    }
    for (const key of Object.keys(select)) {
      if (!names.includes(key) || key === names[col] || key === names[row]) {
        throw Error(`${where}: cannot select along "${key}"`);
      }
    }
    const at = names.map((n, d) => {
      if (d === col || d === row) return 0;
      const index = select[n] ?? (shape[d] === 1 ? 0 : undefined);
      if (!Number.isSafeInteger(index) || index < 0 || index >= shape[d]) {
        throw new RangeError(`${where}: select an index from 0 to ${shape[d] - 1} along "${n}"`);
      }
      return index;
    });
    const band = { ...derived, ...override, width: shape[col], height: shape[row], affine: [...affine] };
    if (band.noData != null) band.noData = within(array.type, band.noData);
    // A band has one noData value. Clear any other that the store declares here.
    const others = "noData" in override ? [] : masks.filter(v => Number.isFinite(v) && v !== band.noData);
    const blank = new Set(others), inner = at.reduce((sum, i, d) => sum + i % chunks[d] * strides[d], 0);
    const [w, h] = [chunks[col], chunks[row]];

    async function readWindow({ x, y, width, height, signal }) {
      signal?.throwIfAborted();
      if (![x, y].every(n => Number.isSafeInteger(n) && n >= 0) || !count(width) || !count(height) ||
          x + width > band.width || y + height > band.height) throw new RangeError("Invalid raster window");
      const data = new Float64Array(width * height), tiles = [];
      for (let v = Math.floor(y / h); v * h < y + height; v++) {
        for (let u = Math.floor(x / w); u * w < x + width; u++) tiles.push([u, v]);
      }
      const stop = new AbortController();
      const either = signal ? AbortSignal.any([signal, stop.signal]) : stop.signal;
      let next = 0;
      const work = async () => {
        while (next < tiles.length) {
          const [u, v] = tiles[next++];
          const index = at.map((i, d) => d === col ? u : d === row ? v : Math.floor(i / chunks[d]));
          const values = await chunk(array, index, either);
          const left = Math.max(x, u * w), right = Math.min(x + width, (u + 1) * w);
          for (let j = Math.max(y, v * h); j < Math.min(y + height, (v + 1) * h); j++) {
            let from = inner + (j - v * h) * strides[row] + (left - u * w) * strides[col];
            let to = (j - y) * width + left - x;
            for (let i = left; i < right; i++, from += strides[col], to++) {
              const value = values ? Number(values[from]) : array.fill;
              data[to] = blank.has(value) ? NaN : value;
            }
          }
        }
      };
      try {
        await Promise.all(Array.from({ length: Math.min(CONCURRENCY, tiles.length) }, work));
      } catch (error) {
        stop.abort(error);
        throw error;
      }
      return { data };
    }
    return { band, pixels: { readWindow } };
  }

  return {
    version, path: array.path, dataType: array.type, dimensions: [...names], shape: [...shape],
    chunkShape: [...chunks], attributes, slab, get usage() { return { ...usage }; },
  };
}

/** A verify hook from store keys to lowercase SHA-256 digests. An object that the list
 * lacks is refused, and so is a listed one that the store does not return. */
export function sha256Verifier(files) {
  const digests = new Map(typeof files[Symbol.iterator] === "function" ? files : Object.entries(files));
  return async (key, bytes) => {
    const expected = digests.get(key);
    if (bytes === null && expected === undefined) return true;
    if (bytes === null) throw Error(`${key}: listed in the manifest but missing from the store`);
    if (expected === undefined) throw Error(`${key}: not listed in the manifest`);
    const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
    const hex = Array.from(digest, byte => byte.toString(16).padStart(2, "0")).join("");
    if (hex !== expected.toLowerCase()) throw Error(`${key}: does not match its SHA-256 in the manifest`);
    return true;
  };
}
