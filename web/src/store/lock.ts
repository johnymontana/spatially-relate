/** Cross-tab ownership of the OPFS store. The store's sync access
 * handles are exclusive — two tabs of this app cannot both hold them —
 * so one tab owns the store at a time, coordinated with the Web Locks
 * API: the owner holds the `spatial-web-import-store` lock for as long
 * as it uses the store, and a second tab that finds it held shows the
 * held-by-another-tab state instead of failing on the OPFS open.
 *
 * Take-over: the second tab asks the owner to release the store over a
 * BroadcastChannel (the owner terminates its worker — its OPFS handles
 * go with it — then answers), and acquires the lock with `steal: true`
 * so even a hung owner cannot block it. The owner's `onLost` fires once
 * it has let the store go. */

const LOCK_NAME = "spatial-web-import-store";
const CHANNEL_NAME = "spatial-web-import-store";

/** How long a take-over waits for the owner's release answer before it
 * steals the lock anyway (the owner tab may be hung). */
const RELEASE_TIMEOUT_MS = 2000;

export interface StoreOwnership {
  /** This tab owns the store: open it and run the app. */
  onReady: () => void;
  /** Another tab owns the store: show the held-by-another-tab state. */
  onHeld: () => void;
  /** This tab owned the store and another tab took it over. */
  onLost: () => void;
  /** Give the store up (terminate the worker) before `onLost` fires. */
  onRelease: () => Promise<void> | void;
}

/** Try to own the store. With `steal`, an already-held lock is broken
 * (the take-over path, after asking the owner to release first). */
export function acquireStore(handlers: StoreOwnership, steal = false): void {
  const channel = new BroadcastChannel(CHANNEL_NAME);
  navigator.locks
    .request(LOCK_NAME, { ifAvailable: !steal, steal }, async (lock) => {
      if (!lock) {
        handlers.onHeld();
        return;
      }
      handlers.onReady();
      // Hold the lock until another tab asks for the store: give ours
      // up, answer, then let the lock go so the taker is granted it.
      await new Promise<void>((resolve) => {
        channel.onmessage = (ev) => {
          if (ev.data !== "release-store") return;
          channel.onmessage = null;
          void Promise.resolve(handlers.onRelease()).then(() => {
            channel.postMessage("store-released");
            handlers.onLost();
            resolve();
          });
        };
      });
    })
    .catch(() => handlers.onHeld());
}

/** Take the store over from the tab holding it: ask it to release (so
 * its OPFS handles close before this tab opens its own), then steal the
 * lock. The same `handlers` drive the rest of the flow. */
export function takeOverStore(handlers: StoreOwnership): void {
  const channel = new BroadcastChannel(CHANNEL_NAME);
  const released = new Promise<void>((resolve) => {
    const timer = setTimeout(() => {
      channel.onmessage = null;
      resolve();
    }, RELEASE_TIMEOUT_MS);
    channel.onmessage = (ev) => {
      if (ev.data !== "store-released") return;
      clearTimeout(timer);
      resolve();
    };
  });
  channel.postMessage("release-store");
  void released.then(() => acquireStore(handlers, true));
}
