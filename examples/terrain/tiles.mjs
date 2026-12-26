// A fixed-resolution local grid of equally sized tiles. See README.md for the wire format.
const check = (ok, reason) => { if (!ok) throw new RangeError(reason); };
const positive = n => Number.isSafeInteger(n) && n > 0;
const fields = ["frame","datum","units","epoch","kind","source","revision","resolution","side"];
export async function sha256(bytes) {
  const hash = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  return Array.from(hash, x => x.toString(16).padStart(2, "0")).join("");
}

// read(id, exactBytes) must enforce the bound before buffering. null means unavailable.
export async function terrainTiles(manifest, { bbox, resolution, read, cache = new Map(),
  maxTransfer = 4 << 20, maxDecoded = 8 << 20, signal }) {
  const { side, frame, source, datum, units, kind, epoch, revision, tiles } = manifest;
  check([maxTransfer,maxDecoded,side].every(positive) && side <= 512 &&
    maxTransfer <= 16 << 20 && maxDecoded <= 32 << 20, "Invalid limits");
  check(Number.isFinite(resolution) && resolution > 0 && resolution === manifest.resolution,
    "Unsupported grid resolution");
  check([frame,source,epoch,revision,datum].every(x => typeof x === "string" &&
    /^[a-z0-9_.-]{1,64}$/i.test(x)) && !/^(unknown|none|unspecified)$/i.test(datum) &&
    ["ground","surface"].includes(kind) && units === "m", "Unknown reference or datum");
  const [west,south,east,north] = bbox;
  check(bbox.length === 4 && bbox.every(Number.isFinite) && west <= east && south <= north,
    "Invalid bounds");
  // Pixel centres are indexed in a local, north-positive metric frame. One-cell halo.
  const x0 = Math.floor(west / resolution) - 1, y0 = Math.floor(south / resolution) - 1;
  const x1 = Math.ceil(east / resolution) + 1, y1 = Math.ceil(north / resolution) + 1;
  const width = x1-x0+1, height = y1-y0+1, cells = width*height;
  check([x0,y0,x1,y1].every(n => Number.isSafeInteger(n) && Math.abs(n) < 1e9)
    && cells*5 <= maxDecoded, "Decoded grid exceeds budget");
  const col0 = Math.floor(x0/side), row0 = Math.floor(y0/side);
  const col1 = Math.floor(x1/side), row1 = Math.floor(y1/side);
  check((col1-col0+1)*(row1-row0+1) <= 64, "Too many tiles");
  const selection = [], missing = [];
  for (let row=row0; row<=row1; row++) for (let col=col0; col<=col1; col++) {
    const id = [col,row].join(",");
    const t = tiles[id];
    if (!t) { missing.push(id); continue; }
    check(fields.every(f => t[f] === manifest[f]) && t.x === col*side && t.y === row*side,
      "Incompatible tile reference or alignment");
    check(/^[0-9a-f]{64}$/.test(t.hash) && t.bytes === side*side*3, "Invalid descriptor");
    selection.push({ id, x:t.x, y:t.y, hash:t.hash, bytes:t.bytes });
  }
  check(selection.reduce((sum,t) => sum+t.bytes,0) <= 16 << 20, "Selected cache exceeds 16 MiB");
  check(cache instanceof Map && cache.size <= 64, "Expected a bounded tile cache");
  const keep = new Set(selection.map(tile => tile.hash));
  for (const key of cache.keys()) if (!keep.has(key)) cache.delete(key);
  const data = new Float32Array(cells), valid = new Uint8Array(cells);
  let transfer = 0, hits = 0;
  for (const tile of selection) {
    signal?.throwIfAborted();
    const { id, hash, bytes } = tile;
    let raw = cache.get(hash);
    if (raw != null) {
      hits++;
    } else {
      check(transfer + bytes <= maxTransfer, "Transfer exceeds budget");
      try { raw = await read(id, bytes); } catch { throw new Error("Tile read failed"); }
      signal?.throwIfAborted();
      if (raw == null) { missing.push(id); continue; }
      transfer += bytes;
    }
    check(raw instanceof Uint8Array && raw.length === bytes, "Invalid tile length");
    // Own a copy during async verification, including on cache hits.
    const copy = new Uint8Array(raw);
    if (await sha256(copy) !== hash) {
      cache.delete(hash);
      throw new RangeError("Unverified tile");
    }
    signal?.throwIfAborted();
    const view = new DataView(copy.buffer);
    for (let k=0; k<side*side; k++) {
      const x = tile.x+(k%side)-x0, y = tile.y+Math.floor(k/side)-y0;
      const mask = view.getUint8(3*k+2);
      check(mask <= 1, "Invalid tile mask");
      if (x>=0 && x<width && y>=0 && y<height) {
        data[y*width+x] = view.getInt16(3*k,true)/10;
        valid[y*width+x] = mask;
      }
    }
    cache.set(hash,copy);
  }
  const band = { source,layer:revision,kind,frame,datum,units,pixel:"center",width,height,
    affine:[resolution,0,x0*resolution,0,resolution,y0*resolution] };
  const metadata = { frame,datum,units,epoch,kind,source,revision,resolution };
  return { band,pixels:{data,valid},transfer,hits,missing,decoded:cells*5,
    samples(result) {
      check(result.band.source === source && result.band.layer === revision &&
        result.band.datum === datum && result.band.frame === frame &&
        result.band.kind === kind && result.band.units === units &&
        result.band.width === width && result.band.height === height &&
        result.band.affine.every((n,i) => n === band.affine[i]), "Unexpected result grid");
      return Array.from(result.values,(value,i) => ({ ...metadata,method:result.method,
        x:result.x[i],y:result.y[i],valid:!!result.valid[i],quality:result.quality[i],
        elevation:result.valid[i] ? value : null }));
    } };
}
