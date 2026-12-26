// A controller belongs to a single queue item. Never replace global fetch or
// attach callbacks to the serialized command envelope.
import { flagsFor, runCommand, bytes, overtureFiles } from "./commands.js";

// A rejection offset is a position in the report, independent of the
// import cursor. Store counts for every window and only one page of rows
// across the operation, even if thousands of windows contain errors.
function recordWindow(report, result, offset) {
  const page = result.details?.rejections;
  report.skipped = (report.skipped ?? 0) + result.skipped;
  report.windows.push({run:result.run, status:result.status, nextOffset:result.nextOffset,
    rowsSent:result.rowsSent, skipped:result.skipped, warningCount:result.warnings.length,
    ...(page ? {rejections:page.counts} : {})});
  if (!page) return;
  const all = report.rejections ??= {version:1, counts:{}, entries:[], total:0, offset, limit:page.limit};
  all.total += page.total;
  for (const [code,n] of Object.entries(page.counts)) all.counts[code] = (all.counts[code] ?? 0) + n;
  all.entries.push(...page.entries.slice(0, all.limit - all.entries.length));
  const end = offset + all.entries.length;
  all.nextOffset = end < all.total ? end : null;
  all.truncated = all.entries.length < all.total;
  all.complete = result.status === "complete" && page.complete;
}

const caches = new WeakMap();
export class RangeCache {
  constructor(maxBytes = 16 * 1024 * 1024) {
    if (!Number.isSafeInteger(maxBytes) || maxBytes < 0) throw new RangeError("Invalid range cache size");
    caches.set(this, { maxBytes, used: 0, entries: new Map() });
  }
  get size() { return caches.get(this).used; }
  clear() { const c = caches.get(this); c.entries.clear(); c.used = 0; }
  evict(url) {
    const c = caches.get(this);
    for (const [key, item] of c.entries) if (item.url === String(url)) {
      c.entries.delete(key);
      c.used -= item.data.length;
    }
  }
}

function remember(cache, key, item) {
  if (!cache || item.data.length > cache.maxBytes || cache.entries.has(key)) return;
  const data = item.data.slice();
  while (cache.used + data.length > cache.maxBytes) {
    const [first, value] = cache.entries.entries().next().value;
    cache.used -= value.data.length;
    cache.entries.delete(first);
  }
  cache.entries.set(key, { ...item, data });
  cache.used += data.length;
}

function pause(ms, signal) {
  signal?.throwIfAborted();
  return new Promise((resolve, reject) => {
    const stop = () => { clearTimeout(timer); reject(signal.reason); };
    const timer = setTimeout(() => { signal?.removeEventListener("abort", stop); resolve(); }, ms);
    signal?.addEventListener("abort", stop, { once: true });
  });
}

function interval(range, header) {
  const m = /^bytes (\d+)-(\d+)\/(\d+)$/.exec(header);
  const [,lo,hi] = /^bytes=(\d*)-(\d+)$/.exec(range) ?? [];
  const [first, last, total] = m?.slice(1).map(Number) ?? [];
  if (!Number.isSafeInteger(total) || last >= total || first > last ||
      (lo ? first !== +lo || last !== +hi : last !== total - 1 || first !== Math.max(0, total - hi))) {
    throw Error("Invalid Content-Range for " + range);
  }
  return { size: last - first + 1, total };
}

async function body(response, expected, receive) {
  const reader = response.body?.getReader();
  if (!reader) {
    if (expected > 0 && Number.isFinite(expected)) throw Error("Truncated response");
    return new Uint8Array();
  }
  const chunks = [];
  let length = 0;
  try {
    for (;;) {
      const {done, value} = await reader.read();
      if (done) break;
      receive(value.length);
      length += value.length;
      if (length > expected) throw Error("Response exceeded requested byte range");
      chunks.push(value);
    }
  } catch (err) {
    await reader.cancel().catch(() => {});
    throw err;
  } finally { reader.releaseLock(); }
  if (length < expected && Number.isFinite(expected)) throw Error("Truncated response");
  const data = new Uint8Array(length);
  let at = 0;
  for (const chunk of chunks) { data.set(chunk, at); at += chunk.length; }
  return data;
}

// A suffix request always validates the object *this time*. Only exact,
// validated 206 data chunks are reusable and only with the same strong ETag.
function downloader(options, report, check, progress, guard, tags) {
  const {signal, cache} = options;
  const versions = new Map();
  const stored = caches.get(cache);
  let reserved = 0, listingPages = 0;
  return async ({url, range, footer}) => {
    const target = new URL(url);
    const share = stored && range && !target.search && !target.hash && !target.username && !target.password;
    const index = target.hostname === "stac.overturemaps.org";
    if (target.searchParams.has("list-type") && target.searchParams.get("prefix")?.startsWith("release/")
        && ++listingPages > 32) throw Error("Overture fallback exceeded 32 listing pages");
    const suffix = range?.startsWith("bytes=-");
    const previous = suffix ? null : versions.get(url);
    const key = JSON.stringify([url, previous?.etag, previous?.total, range]);
    const hit = share && !suffix && previous?.cacheable && stored.entries.get(key);
    guard();
    if (hit) {
      report.reusedBytes += hit.data.length;
      return [206, hit.header, hit.data, true];
    }
    const headers = range ? {Range: range} : {};
    if (share && previous?.etag && !suffix) headers["If-Range"] = previous.etag;
    for (let attempt = 0; ; attempt++) {
      guard();
      let response;
      let pending = 0;
      const reserve = n => {
        check("maxTransferBytes", report.networkBytes + reserved + n);
        reserved += n;
        pending += n;
      };
      try {
        if (range && !suffix) {
          const [a,b] = range.slice(6).split("-").map(Number);
          reserve(b-a+1);
        }
        response = await fetch(url, {method: "GET", credentials: "omit", headers, signal});
        const {status} = response;
        const header = response.headers.get("content-range");
        const length = response.headers.get("content-length");
        const declared = length != null && !response.headers.has("content-encoding") ? Number(length) : Infinity;
        if ([429, 500, 502, 503, 504].includes(status)) throw new TypeError("HTTP " + status);
        if (!response.ok || (range && status !== 206 && !(suffix && status === 200 && declared <= Number(range.slice(7))))) {
          if (range) cache?.evict(url);
          throw Error(range && status === 200 ? "Server ignored Range or source changed" : "HTTP " + status);
        }
        const actual = range && status === 206 ? interval(range, header) : null;
        const expected = actual?.size ?? declared;
        if (Number.isFinite(declared) && expected !== declared) throw Error("Invalid response length");
        if (Number.isFinite(expected) && !pending) reserve(expected);
        const tag = response.headers.get("etag");
        const etag = /^"[^"]*"$/.test(tag) ? tag : null;
        const cacheable = !!(share && etag && !response.redirected &&
          !/no-store|no-cache|private/i.test(response.headers.get("cache-control") || ""));
        if (range && (!cacheable || previous?.etag !== etag && previous)) cache?.evict(url);
        if (previous && (previous.total !== actual?.total || previous.etag !== etag)) {
          throw Error("Source changed during range read");
        }
        let received = 0;
        const data = await body(response, expected, n => {
          const consumed = Math.min(n, pending);
          reserved -= consumed;
          pending -= consumed;
          report.networkBytes += n;
          received += n;
          if (index) report.indexBytes += n;
          if (footer || index || target.searchParams.has("list-type")) report.metadataBytes += n;
          if (index && received > 8 * 1024 * 1024) throw Error("STAC index too large");
          check("maxTransferBytes", report.networkBytes + reserved);
          progress("fetch", report.networkBytes, "bytes");
          guard();
        });
        if (suffix && etag) tags.set(url.split("?")[0], etag);
        if (actual) {
          versions.set(url, { etag, total: actual.total, cacheable: cacheable && (previous?.cacheable ?? true) });
          if (cacheable && previous?.cacheable) {
            try { remember(stored, key, {url, data, header}); } catch { /* Optional cache allocation failed. */ }
          }
        }
        return [status, header, data, false];
      } catch (error) {
        await response?.body?.cancel().catch(() => {});
        guard();
        if (attempt >= 2 || !(error instanceof TypeError || /Truncated/.test(error.message))) throw error;
        const after = response?.headers.get("retry-after");
        const delay = after ? (Number.isFinite(+after) ? +after * 1000 : Date.parse(after) - Date.now()) : 200 * (attempt+1)**2;
        if (delay > 30000) throw error; // do not retry earlier than requested
        await pause(Math.max(0, delay), signal);
      } finally { reserved -= pending; }
    }
  };
}

let sequence = 0;
const importers = new Set(["geo-import", "overture-to-graph", "osm-to-graph", "gtfs-to-graph"]);
const canonical = value => JSON.stringify(value, (_, item) =>
  item && typeof item === "object" && !Array.isArray(item)
    ? Object.fromEntries(Object.keys(item).sort().map(k => [k, item[k]])) : item);
// Keep credentials and local upload folders out of operation diagnostics.
// Plan identity still uses the original source in a private digest.
function reference(value) {
  if (typeof value!=="string") return value;
  if (/^(?:https?|s3):\/\//i.test(value)) {
    try {
      const url=new URL(value);
      url.search=url.hash=url.username=url.password="";
      return url.href;
    } catch {return "[invalid source]";}
  }
  return value.split(/[\\/]/).at(-1);
}

function safeError(error) {
  if (/(?:https?|s3):\/\/\S*(?:[?#]|@)/i.test(String(error))) return Error("Private source failed");
  return error;
}

async function digest(value) {
  const hash = await crypto.subtle.digest("SHA-256", value);
  return [...new Uint8Array(hash)].map(n => n.toString(16).padStart(2,"0")).join("");
}
export async function executeOperation(db, command, flags, input, options = {}, planning = false) {
  const { signal, limits = {}, onProgress, plan } = options;
  const operationId = ++sequence;
  const report = {operationId, command, files: [], indexes: [], metadataBytes: 0, networkBytes: 0,
    reusedBytes: 0, indexBytes: 0, uploadBytes: 0, projectedBytes: 0, transferBytes: 0, uncompressedBytes: 0,
    rowUpperBound: null, unknown: ["peakHeapBytes"], committed: {rowsSent: 0}};
  let failure, stopped = false, decoded = 0, last = -Infinity;
  const stopFetch = new AbortController();
  const guard = () => {
    if (signal?.aborted) throw new DOMException("Spatial operation cancelled", "AbortError");
    if (failure) throw failure;
    stopFetch.signal.throwIfAborted();
  };
  const progress = (phase, completed, unit) => {
    guard();
    if (!onProgress) return;
    if (phase === "fetch" && performance.now() - last < 50) return;
    if (phase === "fetch") last = performance.now();
    onProgress({ operationId, phase, completed, unit });
    guard();
  };
  const check = (name, used) => {
    if (limits[name] != null && used > limits[name]) {
      failure ??= new RangeError(name + " " + limits[name] + " exceeded by planned or observed use " +
        used + " (" + report.networkBytes + " bytes fetched, " + report.committed.rowsSent + " rows committed)");
      throw failure;
    }
  };
  for (const [key, value] of Object.entries(limits)) {
    if (!["maxTransferBytes","maxFeatures","maxDecodedBytes"].includes(key) ||
        !Number.isSafeInteger(value) || value < 0) throw new RangeError("Invalid limit " + key);
  }
  if (planning && !importers.has(command)) throw Error("Only import commands can be planned");
  const tags = new Map();
  const fetchSignal = signal ? AbortSignal.any([signal,stopFetch.signal]) : stopFetch.signal;
  const download = downloader({ ...options, signal: fetchSignal }, report, check, progress, guard, tags);
  let queries = 0, selected = 0;
  const cursors = {
    "geo-import": ["limit","offset"], "overture-to-graph": ["max-rows","offset"],
    "osm-to-graph": ["max-ways","offset"], "geo-enrich": ["from-limit","from-cursor"]
  };
  const validate = () => {
    if (plan && (plan.signature !== report.signature || plan.release !== report.release ||
        canonical(plan.files) !== canonical(report.files))) throw Error("Import plan source, filters or schema changed");
  };
  const ready = () => {
    validate();
    if (planning) { stopped = true; throw Error("Preflight complete"); }
  };
  const controller = (event, payload) => {
    guard();
    const value = JSON.parse(payload);
    switch (event) {
      case "fetch": return download(value);
      case "release": report.release = value; break;
      case "planning": return planning;
      case "index": report.indexes.push(value); break;
      case "file":
        if (tags.has(value.source)) value.etag = tags.get(value.source);
        value.source=reference(value.source);
        report.files.push(value);
        report.rowUpperBound = (report.rowUpperBound ?? 0) + value.rows;
        report.projectedBytes += value.projectedBytes;
        report.transferBytes += value.transferBytes;
        report.uncompressedBytes += value.uncompressedBytes;
        check("maxDecodedBytes", report.uncompressedBytes);
        break;
      case "whole":
        report.files.push({source: reference(value)});
        report.unknown.push("transferBytes", "decodedBytes", "rows");
        ready();
        break;
      case "ready": ready(); break;
      case "query": progress("query", ++queries, "batches"); break;
      case "batch":
        selected += value.rows;
        decoded += value.bytes;
        check("maxFeatures", selected);
        check("maxDecodedBytes", decoded);
        progress("decode", selected, "rows");
        break;
      case "commit":
        report.committed.rowsSent += value.rows;
        for (const [key, n] of Object.entries(value.stats ?? {})) {
          const k = key.replace(/_([a-z])/g, (_, c) => c.toUpperCase());
          if (typeof n === "number") report.committed[k] = (report.committed[k] || 0) + n;
        }
        progress("write", report.committed.rowsSent, "rows");
        break;
    }
  };
  try {
    guard();
    flags = flagsFor(command, flags);
    progress("start", 0, "operations");
    if (signal) await pause(0, signal);
    const remote = typeof input === "string" || input instanceof URL || flags.release || (!input && flags.segments);
    if (importers.has(command) && !remote) {
      let uploads = Array.isArray(input) ? input : input?.files ?? [input];
      if (command === "overture-to-graph") uploads = overtureFiles(flags, uploads);
      if (!uploads.length) throw Error("Expected at least one upload");
      for (const file of uploads.flatMap(f => [f,...(f?.sidecars ?? [])])) {
        const source = file instanceof Blob ? file : file?.bytes;
        const size = source?.size ?? source?.byteLength;
        if (!file?.name || !Number.isSafeInteger(size)) throw TypeError("Expected a named upload with bytes");
        report.uploadBytes += size;
        check("maxTransferBytes", report.uploadBytes);
        check("maxDecodedBytes", report.uploadBytes);
        if (planning || plan) report.files.push({name:reference(file.webkitRelativePath || file.name), format:file.format, size, digest:await digest(await bytes(source))});
        guard();
      }
      report.unknown.push("decodedBytes", "rows");
    }
    if (planning || plan) {
      report.signature = await digest(new TextEncoder().encode(canonical([command,flags,
        remote ? input instanceof URL ? input.href : input : input?.name])));
      if (plan?.signature && plan.signature !== report.signature) throw Error("Import plan source or filters changed");
      if (flags.release === "latest" && plan?.release) flags.release = plan.release;
      if (!remote) ready();
    }
    guard();
    const handle = {spatialControl:controller, execute(...args) {guard(); return db.execute(...args);}};
    let result;
    const size = options.windowSize;
    if (size !== undefined) {
      if (planning || plan || !Object.hasOwn(cursors,command) || !Number.isSafeInteger(size) || size <= 0 ||
          flags.scope || flags[cursors[command][0]]) throw Error("windowSize needs an unplanned, windowable command without a limit or scope");
      const [limit, cursor] = cursors[command];
      flags[limit] = size;
      report.windows = [];
      do {
        report.resume = { [cursor]:flags[cursor] ?? 0 };
        const offset = flags["report-offset"] ?? 0;
        const local = report.rejections
          ? {...flags, "report-offset":Math.max(0,offset - report.rejections.total)} : flags;
        result = await runCommand(handle, command, local, input);
        recordWindow(report, result, offset);
        guard();
        if (result.status !== "window" || result.nextOffset == null) break;
        if (!(result.nextOffset > report.resume[cursor])) throw Error("Non-advancing import cursor");
        flags[cursor] = result.nextOffset;
        report.resume = { [cursor]: result.nextOffset };
        if (flags.release === "latest") flags.release = report.release;
        await pause(0, signal);
      } while (true);
    } else {
      if (Object.hasOwn(cursors,command)) {
        const cursor = cursors[command][1];
        report.resume = { [cursor]:flags[cursor] ?? 0 };
      }
      result = await runCommand(handle, command, flags, input);
    }
    guard();
    if (result.status === "complete") delete report.resume;
    if (planning) throw Error("Import did not supply a plan");
    if (result.details && (remote || options.signal || options.limits || options.onProgress || size || plan)) result.details.execution = report;
    return result;
  } catch (err) {
    stopFetch.abort();
    if (stopped && !signal?.aborted) return report;
    const error = signal?.aborted ? new DOMException("Spatial operation cancelled", "AbortError") : safeError(failure || err);
    if (error && typeof error === "object") error.execution = report;
    throw error;
  }
}
