// Zstandard frames (RFC 8878) in plain JavaScript. zarr.js imports this file when a
// store first needs it. The input comes from the network and is not trusted: every
// length is checked, each loop ends with its input or its output, and nothing is
// written past the limit.
const BLOCK = 128 * 1024;
const SKIPPABLE = 0x184d2a50, MAGIC = 0xfd2fb528;

// Extra bits per length code. Each baseline follows from the ones before it.
const LENGTHS = {
  literal: [...Array(16).fill(0), 1,1,1,1,2,2,3,3,4,6,7,8,9,10,11,12,13,14,15,16],
  match: [...Array(32).fill(0), 1,1,1,1,2,2,3,3,4,4,5,7,8,9,10,11,12,13,14,15,16],
};
const baselines = (bits, from) => Int32Array.from(bits, n => (from += 2 ** n) - 2 ** n);
const LL_BITS = Uint8Array.from(LENGTHS.literal), LL_BASE = baselines(LL_BITS, 0);
const ML_BITS = Uint8Array.from(LENGTHS.match), ML_BASE = baselines(ML_BITS, 3);

const fail = text => { throw Error(text); };
const tooLong = limit => { throw new RangeError(`more than the expected ${limit} bytes`); };
const highest = n => 31 - Math.clz32(n);
const word = (b, i) => b[i] | b[i + 1] << 8 | b[i + 2] << 16 | b[i + 3] << 24;
const mask = n => (1 << n) - 1;

/** The bits before the end mark of a stream that is read backwards. */
function backwards(src, from, to) {
  if (to <= from || !src[to - 1]) fail("corrupt bit stream");
  return (to - from - 1) * 8 + highest(src[to - 1]);
}

/** Entropy tables for one code, reused from frame to frame. */
const table = log => ({ log: 0, symbol: new Uint8Array(1 << log),
  bits: new Uint8Array(1 << log), next: new Uint16Array(1 << log) });
const counts = new Int16Array(256), seen = new Uint16Array(256);

/** Fill a decoding table from `length` probabilities in `counts`. */
function spread(t, log, length) {
  const size = 1 << log, { symbol, bits, next } = t;
  let top = size;
  for (let s = 0; s < length; s++) {
    seen[s] = Math.abs(counts[s]);
    if (counts[s] < 0) symbol[--top] = s;
  }
  const step = (size >> 1) + (size >> 3) + 3;
  let at = 0;
  for (let s = 0; s < length; s++) {
    for (let i = 0; i < counts[s]; i++) {
      symbol[at] = s;
      do at = at + step & size - 1; while (at >= top);
    }
  }
  for (let i = 0; i < size; i++) {
    const n = seen[symbol[i]]++;
    bits[i] = log - highest(n);
    next[i] = (n << bits[i]) - size;
  }
  t.log = log;
}

/** Read the probabilities of a table description. Returns where it ends. */
function describe(t, src, from, to, maxLog, maxLength) {
  let pos = 4, length = 0;
  const peek = n => word(src, from + (pos >> 3)) >>> (pos & 7) & mask(n);
  const log = (src[from] & 15) + 5;
  if (from >= to || log > maxLog) fail("corrupt entropy table");
  let left = 1 << log;
  while (left > 0) {
    if (length >= maxLength || from + (pos >> 3) >= to) fail("corrupt entropy table");
    // Values below the cutoff take one bit less.
    const n = highest(left + 1) + 1, cutoff = mask(n) - (left + 1), half = mask(n - 1);
    let value = peek(n);
    if ((value & half) < cutoff) {
      value &= half;
      pos += n - 1;
    } else {
      if (value > half) value -= cutoff;
      pos += n;
    }
    counts[length++] = --value;
    left -= Math.abs(value);
    for (let more = value === 0; more;) {
      const zeros = peek(2);
      pos += 2;
      if (length + zeros > maxLength) fail("corrupt entropy table");
      for (let i = 0; i < zeros; i++) counts[length++] = 0;
      more = zeros === 3;
    }
  }
  const end = from + (pos + 7 >> 3);
  if (left < 0 || end > to) fail("corrupt entropy table");
  spread(t, log, length);
  return end;
}

const fixed = (log, list) => {
  const t = table(log);
  counts.set(list);
  spread(t, log, list.length);
  return t;
};
// The three codes of a sequence, in the order of their modes in the header.
const CODES = [
  { maxLog: 9, length: 36, standard: fixed(6, [4,3,2,2,2,2,2,2,2,2,2,2,2,1,1,1,2,2,2,2,2,2,2,2,2,3,2,1,1,1,1,1,-1,-1,-1,-1]) },
  { maxLog: 8, length: 32, standard: fixed(5, [1,1,1,1,1,1,2,2,2,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,-1,-1,-1,-1,-1]) },
  { maxLog: 9, length: 53, standard: fixed(6, [1,4,3,2,2,2,2,2,2,...Array(37).fill(1),-1,-1,-1,-1,-1,-1,-1]) },
].map(code => ({ ...code, own: table(code.maxLog) }));

const weights = new Uint8Array(256), weightCode = table(6);
const huffman = { log: 0, ready: false, entry: new Uint16Array(1 << 11) }; // symbol << 4 | bits
const unpacked = new Uint8Array(BLOCK);

/** Read the Huffman code of the literals. Returns where its description ends. */
function readHuffman(src, from, to) {
  if (from >= to) fail("corrupt Huffman table");
  const head = src[from++];
  let n = 0, end;
  if (head >= 128) {
    n = head - 127;
    end = from + (n + 1 >> 1);
    if (end > to) fail("corrupt Huffman table");
    for (let i = 0; i < n; i++) weights[i] = i & 1 ? src[from + (i >> 1)] & 15 : src[from + (i >> 1)] >> 4;
  } else {
    end = from + head;
    if (end > to) fail("corrupt Huffman table");
    const start = describe(weightCode, src, from, end, 6, 256), { log, symbol, bits, next } = weightCode;
    let pos = backwards(src, start, end);
    const read = count => word(src, start + ((pos -= count) >> 3)) >>> (pos & 7) & mask(count);
    let one = read(log), two = read(log);
    if (pos < 0) fail("corrupt Huffman table");
    // Two states take turns until one of them needs bits from before the start.
    while (true) {
      if (n > 253) fail("corrupt Huffman table");
      weights[n++] = symbol[one];
      one = next[one] + read(bits[one]);
      if (pos < 0) {
        weights[n++] = symbol[two];
        break;
      }
      [one, two] = [two, one];
    }
  }
  let sum = 0, longest = 0;
  for (let i = 0; i < n; i++) {
    if (weights[i] > 11) fail("corrupt Huffman table");
    sum += 1 << weights[i] >> 1;
  }
  const log = highest(sum) + 1, rest = (1 << log) - sum;
  // The last weight is implied: it completes a power of two.
  if (!sum || log > 11 || rest & rest - 1) fail("corrupt Huffman table");
  weights[n++] = highest(rest) + 1;
  for (let i = 0; i < n; i++) longest += weights[i] === 1;
  if (longest < 2) fail("corrupt Huffman table");
  for (let weight = 1, at = 0; weight <= log; weight++) {
    for (let s = 0; s < n; s++) {
      if (weights[s] === weight) huffman.entry.fill(s << 4 | log + 1 - weight, at, at += 1 << weight - 1);
    }
  }
  huffman.log = log;
  huffman.ready = true;
  return end;
}

/** Decode one Huffman stream into out[at, end). It must use every bit. */
function literalStream(src, from, to, out, at, end) {
  const { log, entry } = huffman, low = mask(log);
  let pos = backwards(src, from, to);
  while (at < end) {
    // 24 to 31 unread bits hold two codes of at most 11.
    const i = pos - 24 >> 3, bits = word(src, from + i);
    let left = pos - 8 * i;
    let code = entry[bits >>> left - log & low];
    out[at++] = code >> 4;
    left -= code & 15;
    if (at < end) {
      code = entry[bits >>> left - log & low];
      out[at++] = code >> 4;
      left -= code & 15;
    }
    pos = 8 * i + left;
  }
  if (pos !== 0) fail("corrupt literals");
}

const literals = { bytes: unpacked, at: 0, size: 0 };

/** Read the literals section of a block. Returns where it ends. */
function readLiterals(src, from, to, room, full) {
  if (from >= to) fail("truncated block");
  const kind = src[from] & 3, format = src[from] >> 2 & 3;
  const bytes = kind < 2 ? [1, 2, 1, 3][format] : [3, 3, 4, 5][format];
  if (from + bytes > to) fail("truncated block");
  const head = word(src, from) >>> 0;
  from += bytes;
  if (kind < 2) {
    const size = (head & 2 ** (8 * bytes) - 1) >>> (bytes === 1 ? 3 : 4), end = from + (kind ? 1 : size);
    if (size > room) full();
    if (end > to) fail("corrupt literals");
    if (kind) unpacked.fill(src[from], 0, size);
    Object.assign(literals, { bytes: kind ? unpacked : src, at: kind ? 0 : from, size });
    return end;
  }
  const width = [10, 10, 14, 18][format];
  const size = head >>> 4 & mask(width);
  // The widest form takes 40 bits, of which the fifth byte holds the last eight.
  const stored = width === 18 ? head >>> 22 | src[from - 1] << 10 : head >>> 4 + width & mask(width);
  const end = from + stored;
  if (size > room) full();
  if (end > to) fail("corrupt literals");
  if (kind === 2) from = readHuffman(src, from, end);
  else if (!huffman.ready) fail("literals reuse a Huffman table that was never sent");
  if (format === 0) literalStream(src, from, end, unpacked, 0, size);
  else {
    const part = size + 3 >> 2;
    if (from + 6 > end || 3 * part > size) fail("corrupt literals");
    let at = from + 6;
    for (let i = 0; i < 4; i++) {
      const next = i === 3 ? end : at + (src[from + 2 * i] | src[from + 2 * i + 1] << 8);
      if (next > end) fail("corrupt literals");
      literalStream(src, at, next, unpacked, i * part, i === 3 ? size : (i + 1) * part);
      at = next;
    }
  }
  Object.assign(literals, { bytes: unpacked, at: 0, size });
  return end;
}

/** Decode a compressed block of at most `most` bytes at out[at] and return the new end.
 * Matches reach back to `start`. */
function block(src, from, to, out, start, at, most, limit, tables, repeats) {
  const end = Math.min(at + most, limit);
  const full = () => end === limit ? tooLong(limit) : fail("a block is larger than its frame allows");
  from = readLiterals(src, from, to, end - at, full);
  const { bytes } = literals, stop = literals.at + literals.size;
  let lit = literals.at;
  if (from >= to) fail("truncated block");
  let count = src[from++];
  if (count > 127) {
    const more = count === 255 ? 2 : 1;
    if (from + more > to) fail("truncated block");
    count = more === 2 ? 0x7f00 + src[from] + (src[from + 1] << 8) : (count - 128 << 8) + src[from];
    from += more;
  }
  if (count) {
    if (from >= to) fail("truncated block");
    const modes = src[from++];
    if (modes & 3) fail("reserved sequence mode");
    for (let i = 0; i < 3; i++) {
      const mode = modes >> 6 - 2 * i & 3, { own, standard, maxLog, length } = CODES[i];
      if (mode === 0) tables[i] = standard;
      else if (mode === 1) {
        if (from >= to || src[from] >= length) fail("corrupt sequence table");
        own.log = own.bits[0] = own.next[0] = 0;
        own.symbol[0] = src[from++];
        tables[i] = own;
      } else if (mode === 2) {
        from = describe(own, src, from, to, maxLog, length);
        tables[i] = own;
      } else if (!tables[i]) fail("sequences reuse a table that was never sent");
    }
    const [{ symbol: llSymbol, bits: llBits, next: llNext, log: llLog },
      { symbol: ofSymbol, bits: ofBits, next: ofNext, log: ofLog },
      { symbol: mlSymbol, bits: mlBits, next: mlNext, log: mlLog }] = tables;
    let pos = backwards(src, from, to), [one, two, three] = repeats;
    let ll = word(src, from + ((pos -= llLog) >> 3)) >>> (pos & 7) & mask(llLog);
    let of = word(src, from + ((pos -= ofLog) >> 3)) >>> (pos & 7) & mask(ofLog);
    let ml = word(src, from + ((pos -= mlLog) >> 3)) >>> (pos & 7) & mask(mlLog);
    while (true) {
      const ofCode = ofSymbol[of], llCode = llSymbol[ll], mlCode = mlSymbol[ml];
      let offset;
      if (ofCode > 24) { // More than one read can give.
        pos -= ofCode - 24;
        offset = 2 ** ofCode + (word(src, from + (pos >> 3)) >>> (pos & 7) & mask(ofCode - 24)) * 2 ** 24;
        pos -= 24;
        offset += word(src, from + (pos >> 3)) >>> (pos & 7) & mask(24);
      } else {
        pos -= ofCode;
        offset = (1 << ofCode) + (word(src, from + (pos >> 3)) >>> (pos & 7) & mask(ofCode));
      }
      let match = ML_BASE[mlCode], run = LL_BASE[llCode];
      if (mlCode > 31) {
        pos -= ML_BITS[mlCode];
        match += word(src, from + (pos >> 3)) >>> (pos & 7) & mask(ML_BITS[mlCode]);
      }
      if (llCode > 15) {
        pos -= LL_BITS[llCode];
        run += word(src, from + (pos >> 3)) >>> (pos & 7) & mask(LL_BITS[llCode]);
      }
      if (offset > 3) {
        offset -= 3;
        three = two;
        two = one;
        one = offset;
      } else {
        // One of the last three offsets, or one less than the latest.
        const which = offset - (run ? 1 : 0);
        offset = which === 0 ? one : which === 1 ? two : which === 2 ? three : one - 1;
        if (which > 1) three = two;
        if (which > 0) two = one;
        one = offset;
      }
      if (pos < 0 || run > stop - lit) fail("corrupt sequences");
      if (run + match > end - at) full();
      if (run > 64) {
        out.set(bytes.subarray(lit, lit + run), at);
        at += run;
        lit += run;
      } else for (const last = at + run; at < last;) out[at++] = bytes[lit++];
      if (offset < 1 || offset > at - start) fail("a match reaches outside the frame");
      if (offset >= match && match > 64) {
        out.copyWithin(at, at - offset, at - offset + match);
        at += match;
      } else for (const last = at + match; at < last; at++) out[at] = out[at - offset];
      if (--count === 0) break;
      ll = llNext[ll] + (word(src, from + ((pos -= llBits[ll]) >> 3)) >>> (pos & 7) & mask(llBits[ll]));
      ml = mlNext[ml] + (word(src, from + ((pos -= mlBits[ml]) >> 3)) >>> (pos & 7) & mask(mlBits[ml]));
      of = ofNext[of] + (word(src, from + ((pos -= ofBits[of]) >> 3)) >>> (pos & 7) & mask(ofBits[of]));
    }
    if (pos !== 0) fail("corrupt sequences");
    repeats[0] = one;
    repeats[1] = two;
    repeats[2] = three;
  } else if (from !== to) fail("corrupt sequences");
  if (stop - lit > end - at) full();
  out.set(bytes.subarray(lit, stop), at);
  return at + stop - lit;
}

const P1 = 0x9e3779b185ebca87n, P2 = 0xc2b2ae3d27d4eb4fn, P3 = 0x165667b19e3779f9n,
  P4 = 0x85ebca77c2b2ae63n, P5 = 0x27d4eb2f165667c5n;
const u64 = n => BigInt.asUintN(64, n);
const turn = (n, by) => u64(n << by) | n >> 64n - by;
const round = (sum, lane) => u64(turn(u64(sum + u64(lane * P2)), 31n) * P1);

/** The 32-byte stripes of XXH64, on 32-bit halves of each lane. BigInt is eight times slower. */
function stripes(view, end, state) {
  const sums = Int32Array.from(state.flatMap(n => [n, n >> 32n]), n => Number(BigInt.asIntN(32, n)));
  for (let at = 0; at < end; at += 32) {
    for (let i = 0; i < 8; i += 2) {
      // sum += lane * P2, where a product of halves is carried in 16-bit steps.
      const low = view.getInt32(at + 4 * i, true), high = view.getInt32(at + 4 * i + 4, true);
      let a = low & 0xffff, b = low >>> 16;
      let t = Math.imul(a, 0xeb4f) >>> 0, u = Math.imul(b, 0xeb4f) + (t >>> 16) >>> 0;
      let v = Math.imul(a, 0x27d4) + (u & 0xffff) >>> 0;
      const sum = (sums[i] >>> 0) + ((v << 16 | t & 0xffff) >>> 0);
      const top = Math.imul(b, 0x27d4) + (u >>> 16) + (v >>> 16) + Math.imul(low, 0xc2b2ae3d) +
        Math.imul(high, 0x27d4eb4f) + sums[i + 1] + (sum > 0xffffffff ? 1 : 0) | 0;
      // Turn it left by 31 bits and multiply by P1.
      const l = sum << 31 | top >>> 1, h = top << 31 | (sum | 0) >>> 1;
      a = l & 0xffff;
      b = l >>> 16;
      t = Math.imul(a, 0xca87) >>> 0;
      u = Math.imul(b, 0xca87) + (t >>> 16) >>> 0;
      v = Math.imul(a, 0x85eb) + (u & 0xffff) >>> 0;
      sums[i] = v << 16 | t & 0xffff;
      sums[i + 1] = Math.imul(b, 0x85eb) + (u >>> 16) + (v >>> 16) + Math.imul(l, 0x9e3779b1) +
        Math.imul(h, 0x85ebca87) | 0;
    }
  }
  return state.map((_, i) => BigInt(sums[2 * i + 1] >>> 0) << 32n | BigInt(sums[2 * i] >>> 0));
}

/** The low half of XXH64, which a frame may end with. */
function checksum(data) {
  const view = new DataView(data.buffer, data.byteOffset, data.length);
  const { length } = data;
  let at = 0, hash = P5;
  if (length >= 32) {
    at = length - length % 32;
    const [a, b, c, d] = stripes(view, at, [u64(P1 + P2), P2, 0n, u64(-P1)]);
    hash = u64(turn(a, 1n) + turn(b, 7n) + turn(c, 12n) + turn(d, 18n));
    for (const lane of [a, b, c, d]) hash = u64((hash ^ round(0n, lane)) * P1 + P4);
  }
  hash = u64(hash + BigInt(length));
  for (; at + 8 <= length; at += 8) hash = u64(turn(hash ^ round(0n, view.getBigUint64(at, true)), 27n) * P1 + P4);
  if (at + 4 <= length) {
    hash = u64(turn(hash ^ u64(BigInt(view.getUint32(at, true)) * P1), 23n) * P2 + P3);
    at += 4;
  }
  for (; at < length; at++) hash = u64(turn(hash ^ u64(BigInt(data[at]) * P5), 11n) * P1);
  hash = u64((hash ^ hash >> 33n) * P2);
  hash = u64((hash ^ hash >> 29n) * P3);
  return Number(BigInt.asUintN(32, hash ^ hash >> 32n));
}

/** Decode every frame of `src`, to at most `limit` bytes. `out` receives them when it is given. */
export function decodeZstd(src, limit, out) {
  let from = 0, at = 0;
  const need = n => { if (n > src.length - from) fail("truncated frame"); };
  while (from < src.length) {
    need(4);
    const magic = word(src, from) >>> 0;
    from += 4;
    if (magic >>> 4 === SKIPPABLE >>> 4) {
      need(4);
      const size = word(src, from) >>> 0;
      from += 4;
      need(size);
      from += size;
      continue;
    }
    if (magic !== MAGIC) fail("not a Zstandard frame");
    need(1);
    const head = src[from++], single = head >> 5 & 1;
    if (head & 8) fail("reserved frame header bit");
    const named = [0, 1, 2, 4][head & 3], sized = [single, 2, 4, 8][head >> 6];
    need(1 - single + named + sized);
    let window = Infinity;
    if (!single) {
      const exponent = src[from] >> 3, base = 2 ** (10 + exponent);
      window = base + base / 8 * (src[from++] & 7);
    }
    let dictionary = 0, size = null;
    for (let i = 0; i < named; i++) dictionary += src[from++] * 2 ** (8 * i);
    if (dictionary) fail(`needs the Zstandard dictionary ${dictionary}`);
    for (let i = 0; i < sized; i++) size += src[from++] * 2 ** (8 * i);
    if (sized === 2) size += 256;
    if (size > limit - at) tooLong(limit);
    out ??= new Uint8Array(limit); // Only once a header has promised no more than that.
    const start = at, tables = [null, null, null], repeats = [1, 4, 8];
    const most = Math.min(BLOCK, size !== null && single ? size : window);
    huffman.ready = false;
    for (let last = 0; !last;) {
      need(3);
      const header = src[from] | src[from + 1] << 8 | src[from + 2] << 16;
      from += 3;
      last = header & 1;
      const kind = header >> 1 & 3, length = header >> 3;
      if (kind === 3 || length > most) fail("corrupt block header");
      need(kind === 1 ? 1 : length);
      if (kind === 2) {
        at = block(src, from, from + length, out, start, at, most, limit, tables, repeats);
        from += length;
      } else {
        if (length > limit - at) tooLong(limit);
        if (kind === 1) out.fill(src[from++], at, at + length);
        else {
          out.set(src.subarray(from, from + length), at);
          from += length;
        }
        at += length;
      }
    }
    if (size !== null && at - start !== size) fail(`frame holds ${at - start} bytes, not the ${size} it declares`);
    if (head & 4) {
      need(4);
      if (word(src, from) >>> 0 !== checksum(out.subarray(start, at))) fail("checksum does not match");
      from += 4;
    }
  }
  if (!out || !src.length) fail("no Zstandard frame");
  return out.subarray(0, at);
}
