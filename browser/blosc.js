// Blosc 1 frames in plain JavaScript, as numcodecs and zarr-python write them. zarr.js
// imports this file when a store first needs it. The input is not trusted: see zstd.js.
import { decodeZstd } from "./zstd.js";

const fail = text => { throw Error(text); };
const word = (b, i) => b[i] | b[i + 1] << 8 | b[i + 2] << 16 | b[i + 3] << 24;

/** Repeat what was written `distance` bytes earlier. The two ranges may overlap. */
function repeat(out, at, distance, length) {
  if (distance < 1 || distance > at) fail("a match reaches outside the block");
  if (length > out.length - at) fail("a block decodes to more than its size");
  if (distance === 1) out.fill(out[at - 1], at, at + length);
  else if (distance >= length && length > 64) out.copyWithin(at, at - distance, at - distance + length);
  else for (let i = at; i < at + length; i++) out[i] = out[i - distance];
  return at + length;
}

/** Copy `length` bytes that were stored as they are. */
function copy(src, from, out, at, length) {
  if (length > src.length - from) fail("truncated block");
  if (length > out.length - at) fail("a block decodes to more than its size");
  if (length > 64) out.set(src.subarray(from, from + length), at);
  else for (let i = 0; i < length; i++) out[at + i] = src[from + i];
  return at + length;
}

/** An LZ4 block. LZ4HC writes the same format. */
function lz4(src, out) {
  let from = 0, at = 0;
  const extend = length => {
    for (let more = length === 15; more;) {
      if (from >= src.length) fail("truncated block");
      length += src[from];
      more = src[from++] === 255;
    }
    return length;
  };
  while (from < src.length) {
    const token = src[from++], run = extend(token >> 4);
    at = copy(src, from, out, at, run);
    from += run;
    if (from === src.length) return at; // The last sequence has no match.
    if (from + 2 > src.length) break;
    const distance = src[from] | src[from + 1] << 8;
    from += 2;
    at = repeat(out, at, distance, extend(token & 15) + 4);
  }
  fail("truncated block");
}

/** BloscLZ, the FastLZ variant that Blosc uses unless told otherwise. */
function blosclz(src, out) {
  let from = 0, at = 0, first = true;
  while (from < src.length) {
    const token = first ? src[from++] & 31 : src[from++];
    first = false;
    if (token < 32) {
      at = copy(src, from, out, at, token + 1);
      from += token + 1;
      if (from === src.length) return at;
      continue;
    }
    let length = (token >> 5) + 2, code = 255;
    if (length === 9) {
      while (code === 255 && from < src.length) length += code = src[from++];
    }
    let distance = (token & 31) << 8 | src[from++];
    if (distance === 0x1fff) { // Farther than the 13 bits of a token reach.
      distance += src[from] << 8 | src[from + 1];
      from += 2;
    }
    if (from >= src.length) break; // A frame always ends with a literal.
    at = repeat(out, at, distance + 1, length);
  }
  fail("truncated block");
}

const INNER = [
  ["blosclz", blosclz],
  ["lz4", lz4],
  ["snappy"],
  ["zlib", async (src, out, inflate) => {
    const bytes = await inflate(src, out.length);
    out.set(bytes);
    return bytes.length;
  }],
  ["zstd", (src, out) => decodeZstd(src, out.length, out).length],
];

/** Undo the byte shuffle: byte j of every element was stored together. */
function unshuffle(src, out, size) {
  const n = Math.floor(out.length / size);
  for (let j = 0, from = 0; j < size; j++) {
    for (let at = j, i = 0; i < n; i++, at += size) out[at] = src[from++];
  }
  out.set(src.subarray(n * size, out.length), n * size);
}

/** Undo the bit shuffle: bit k of every element was stored together. */
function unshuffleBits(src, out, size) {
  const n = Math.floor(out.length / size), row = n >> 3;
  // Blosc leaves a block alone when its elements do not fill whole bytes.
  if (n & 7) return out.set(src.subarray(0, out.length));
  for (let j = 0; j < size; j++) {
    for (let i = 0, a = 8 * j * row; i < row; i++, a++) {
      // Transpose the 8 by 8 bits that hold byte j of eight elements.
      let b = a + 4 * row, t;
      let low = src[a] | src[a + row] << 8 | src[a + 2 * row] << 16 | src[a + 3 * row] << 24;
      let high = src[b] | src[b + row] << 8 | src[b + 2 * row] << 16 | src[b + 3 * row] << 24;
      t = (low ^ low >>> 7) & 0x00aa00aa;
      low ^= t ^ t << 7;
      t = (high ^ high >>> 7) & 0x00aa00aa;
      high ^= t ^ t << 7;
      t = (low ^ low >>> 14) & 0x0000cccc;
      low ^= t ^ t << 14;
      t = (high ^ high >>> 14) & 0x0000cccc;
      high ^= t ^ t << 14;
      t = low & 0x0f0f0f0f | high << 4 & 0xf0f0f0f0;
      high = low >>> 4 & 0x0f0f0f0f | high & 0xf0f0f0f0;
      b = 8 * i * size + j;
      out[b] = t;
      out[b += size] = t >> 8;
      out[b += size] = t >> 16;
      out[b += size] = t >> 24;
      out[b += size] = high;
      out[b += size] = high >> 8;
      out[b += size] = high >> 16;
      out[b + size] = high >> 24;
    }
  }
  out.set(src.subarray(n * size, out.length), n * size);
}

/** Decode one frame to at most `limit` bytes. `inflate(bytes, limit)` decodes a zlib stream. */
export async function decodeBlosc(src, limit, inflate) {
  if (src.length < 16) fail("truncated header");
  const [version, variant, flags, size] = src;
  const [total, blockSize, stored] = [4, 8, 12].map(i => word(src, i) >>> 0);
  // The format versions that blosc2.h lists for Blosc 2.
  if (version >= 3 && version <= 6) fail(`unsupported Blosc 2 chunk (format version ${version})`);
  if (version !== 2) fail(`unsupported Blosc format version ${version}`);
  if (flags & 8) fail("reserved header flag");
  if (total > limit) throw new RangeError(`more than the expected ${limit} bytes`);
  if (stored !== src.length) fail(`frame holds ${src.length} bytes, not the ${stored} it declares`);
  if (!size || !blockSize || blockSize > total) fail("corrupt header");
  if (flags & 2) { // Blosc stores what it cannot shrink, without shuffling it.
    if (stored !== total + 16) fail("corrupt header");
    return src.subarray(16);
  }
  const [name, inner] = INNER[flags >> 5] ?? [`number ${flags >> 5}`];
  if (!inner) fail(`unsupported Blosc compressor ${name}`);
  if (variant !== 1) fail(`unsupported ${name} format version ${variant} in Blosc`);
  const blocks = Math.ceil(total / blockSize);
  if (16 + 4 * blocks > stored) fail("corrupt header");
  const undo = flags & 1 && size > 1 ? unshuffle : flags & 4 ? unshuffleBits : null;
  const out = new Uint8Array(total), scratch = undo && new Uint8Array(blockSize);
  // Offsets may name the same stream twice. Count what is read, or a small frame could
  // ask for the same work once per block.
  let unread = stored - 16 - 4 * blocks;
  for (let i = 0; i < blocks; i++) {
    const block = out.subarray(i * blockSize, (i + 1) * blockSize), { length } = block;
    const target = undo ? scratch.subarray(0, length) : block;
    // Some compressors split a full block into one stream per byte of an element.
    const split = !(flags & 16) && size <= 16 && length === blockSize && length >= 128 * size;
    const part = split ? length / size : length;
    if (!Number.isInteger(part)) fail("corrupt header");
    let from = word(src, 16 + 4 * i);
    for (let at = 0; at < length; at += part) {
      if (from < 16 || from + 4 > stored) fail("corrupt block offset");
      const bytes = word(src, from);
      from += 4;
      if (bytes < 0 || bytes > stored - from) fail("truncated block");
      if ((unread -= 4 + bytes) < 0) fail("blocks share the same bytes");
      const data = src.subarray(from, from + bytes), to = target.subarray(at, at + part);
      if (bytes === part) to.set(data);
      else {
        const pending = inner(data, to, inflate), count = typeof pending === "number" ? pending : await pending;
        if (count !== part) fail(`a block decodes to ${count} bytes, not ${part}`);
      }
      from += bytes;
    }
    if (undo) undo(target, block, size);
  }
  return out;
}
