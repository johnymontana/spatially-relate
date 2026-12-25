// Dedicated module worker. Both files are local browser File objects.
// A failed route can be corrected by posting another request to this worker.
import { openSpatial, type RouteStop, type TrackInput } from "@johnymontana/spatially-relate";

type Request = { cancel: true } | {
  roads: File;
  stops: RouteStop[];
  track?: TrackInput;
};

let active: AbortController | undefined;
self.onmessage = async ({ data }: MessageEvent<Request>) => {
  if ("cancel" in data) {
    active?.abort();
    return;
  }
  if (active) return;
  active = new AbortController();
  const { signal } = active;
  const onProgress = (progress: unknown) => postMessage({ progress });
  try {
    const db = await openSpatial();
    try {
      await db.run("osm-to-graph", { network: "drive" }, data.roads, { signal });
      const router = await db.router({ profile: "drive", "snap-mode": "edge" });
      try {
        const trip = router.waypoints(data.stops);
        if (!trip.ok) {
          postMessage({ error: trip.reason, leg: trip.leg, stop: trip.stop });
          return;
        }
        postMessage({ trip });
        const choices = await router.alternatives(data.stops,
          { count: 3, maxOverlap: 0.8, budget: 32, signal, onProgress });
        postMessage({ choices });
        if (data.track) {
          const matched = await router.matchTrack(data.track, { signal, onProgress });
          postMessage({ matched });
        }
      } finally { router.free(); }
    } finally { await db.close(); }
  } catch {
    // Keep the track and its metadata out of diagnostics.
    postMessage({ error: signal.aborted ? "Cancelled" : "Check the network and track inputs" });
  } finally { active = undefined; }
};
