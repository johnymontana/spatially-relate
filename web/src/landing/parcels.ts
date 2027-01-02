/** Parcels of this project's published release. `parcel-to-graph` reads and
 * checks it in a worker of its own, which ends with the request. */
import type { Dataset } from "./ingest";
import type { Place, Ring } from "./model";

export type Parcels = Required<Pick<Dataset, "Parcel" | "parcelRelease" | "parcelCredit">>;
export type Reply = { release: string; credit: string; parcels: Place[] } | { error: string };

let cached: { key: string; data: Parcels } | undefined;

export async function parcels(ring: Ring, signal: AbortSignal): Promise<Parcels> {
  signal.throwIfAborted();
  const key = JSON.stringify(ring);
  // A change of processing keeps the drawing.
  if (cached?.key === key) return cached.data;
  const live = AbortSignal.any([signal, AbortSignal.timeout(60000)]);
  const worker = new Worker(new URL("./parcels-worker.ts", import.meta.url), { type: "module" });
  try {
    const reply = await new Promise<Reply>((resolve, reject) => {
      live.addEventListener("abort", () => reject(live.reason), { once: true });
      worker.onmessage = ({ data }: MessageEvent<Reply>) => resolve(data);
      worker.onerror = () => reject(new Error("Could not start the parcel worker."));
      worker.postMessage(ring);
    });
    if ("error" in reply) throw new Error(reply.error);
    const data = { Parcel: reply.parcels, parcelRelease: reply.release, parcelCredit: reply.credit };
    cached = { key, data };
    return data;
  } catch (error) {
    signal.throwIfAborted();
    if (live.aborted) throw new Error("The parcel download timed out. Try a smaller area.");
    throw new Error("Could not load parcels. Check your connection and try again.", { cause: error });
  } finally {
    worker.terminate();
  }
}
