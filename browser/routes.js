import { lineOperation } from "./generated/relate_geo_web.js";

function evaluate(line, options) {
  return JSON.parse(lineOperation(JSON.stringify(line), JSON.stringify(options)));
}

export const linear = {
  corridor(line, radiusM) {
    return evaluate(line, { op: "corridor", radius: radiusM });
  },
  substring(line, start, end, unit = "m") {
    return evaluate(line, { op: "substring", start, end, unit });
  },
  project(line, points, radiusM) {
    return evaluate(line, { op: "project", points, radius: radiusM });
  },
};

function progress(phase, signal, onProgress) {
  return async (done, total) => {
    signal?.throwIfAborted();
    onProgress?.({ phase, done, total });
    // Let a worker receive cancellation messages between bounded searches.
    if (signal) {
      await new Promise(resolve => setTimeout(resolve, 0));
      signal.throwIfAborted();
    }
  };
}

// Only legacy named CRSs with known longitude/latitude semantics can
// accompany geographic track coordinates. Never follow a CRS link.
const geographicNames = new Set([
  "EPSG:4326", "URN:OGC:DEF:CRS:EPSG::4326",
  "OGC:CRS84", "URN:OGC:DEF:CRS:OGC:1.3:CRS84", "URN:OGC:DEF:CRS:OGC::CRS84",
]);
function checkTrackFrame({ frame, crs }, expected) {
  if (frame !== undefined && frame !== expected) throw Error("Track contains mixed frames");
  if (crs === undefined) return;
  const name = crs?.properties?.name;
  if (expected !== "WGS84" || crs?.type !== "name" || typeof name !== "string" ||
      !geographicNames.has(name.toUpperCase())) throw Error("Unsupported track CRS");
}

export async function trackParts(track) {
  if (track instanceof Blob) track = await track.text();
  if (typeof track === "string") {
    if (track.trimStart().startsWith("<")) return { frame: "WGS84", text: track.trimStart() };
    try { track = JSON.parse(track); }
    catch { throw Error("Invalid GeoJSON track"); }
  }
  const frame = track.frame ?? "WGS84";
  const lines = [];
  const collection = track.type === "FeatureCollection";
  if (collection) checkTrackFrame(track, frame);
  for (const feature of collection ? track.features : [track]) {
    checkTrackFrame(feature, frame);
    const geom = feature.geometry ?? feature;
    if (geom !== feature) checkTrackFrame(geom, frame);
    if (geom.type === "LineString") lines.push(geom.coordinates);
    else if (geom.type === "MultiLineString") lines.push(...geom.coordinates);
    else throw Error("Expected a track of LineString or MultiLineString geometries");
  }
  // No properties, timestamps, elevation or extra positions enter the
  // search. GPX takes a separate parser that retains each trkseg.
  return { frame, text: JSON.stringify(lines.map(line => line.map(([x, y]) => [x, y]))) };
}

export function routing(router) {
  return Object.assign(router, {
    waypoints(stops) {
      return JSON.parse(router.waypointsJson(JSON.stringify(stops)));
    },
    async alternatives(stops, { count = 3, maxOverlap = 0.8, budget = 32, signal, onProgress } = {}) {
      signal?.throwIfAborted();
      const request = JSON.stringify({ stops, count, maxOverlap, budget });
      return JSON.parse(await router.alternativesJson(request, progress("alternatives", signal, onProgress)));
    },
    async matchTrack(input, { candidates = 4, maxJumpM = 1000, ambiguityM = 3, radiusM, headings, timesS, accuracyM, maxGapS, maxSpeedMps, levels, segmentLevels, signal, onProgress } = {}) {
      signal?.throwIfAborted();
      const { frame, text } = await trackParts(input);
      signal?.throwIfAborted();
      const request = JSON.stringify({ frame, candidates, maxJumpM, ambiguityM, radiusM, headings,
        timesS, accuracyM, maxGapS, maxSpeedMps, levels, segmentLevels }, (_, value) => {
        if (typeof value === "number" && !Number.isFinite(value)) throw new TypeError("Expected finite track options");
        return value;
      });
      return JSON.parse(await router.matchTrackJson(text, request, progress("matching", signal, onProgress)));
    },
  });
}

/** Parse the six synchronous text methods only. This facade owns no
 * resources. Its closures and lifetime are those of the supplied router. */
export function decodedRouter(router) {
  return {
    describe: () => JSON.parse(router.describe()),
    path: (x, y, u, v) => JSON.parse(router.path(x, y, u, v)),
    isochrone: (x, y, limits) => JSON.parse(router.isochrone(x, y, limits)),
    close: (x, y) => JSON.parse(router.close(x, y)),
    closures: () => JSON.parse(router.closures()),
    reopen: () => JSON.parse(router.reopen()),
  };
}
