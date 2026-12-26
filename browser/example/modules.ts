// Fixed versioned assets only. The page owns compilation, each job owns
// its own database and can terminate without interrupting a shared fetch.
const modules = new Map<string, Promise<WebAssembly.Module>>();
async function compile(url: string) {
  const response = await fetch(url);
  if (!response.ok) throw Error("Module request failed");
  if (
    response.headers.get("content-type")?.toLowerCase() === "application/wasm" &&
    WebAssembly.compileStreaming
  )
    return WebAssembly.compileStreaming(response);
  return WebAssembly.compile(await response.arrayBuffer());
}
function load(url: string) {
  if (!modules.has(url))
    modules.set(
      url,
      compile(url).catch((error) => {
        modules.delete(url);
        throw error;
      }),
    );
  return modules.get(url)!;
}
export async function job(
  urls: { relateWasm: string; spatialWasm?: string; rasterWasm?: string },
  options: { signal?: AbortSignal; byUrl?: boolean; port?: MessagePort; source?: string } = {},
) {
  const { signal, byUrl, port, source } = options;
  signal?.throwIfAborted();
  const assets = byUrl
    ? urls
    : Object.fromEntries(
        await Promise.all(Object.entries(urls).map(async ([key, url]) => [key, await load(url)])),
      );
  signal?.throwIfAborted();
  return new Promise((resolve, reject) => {
    const worker = new Worker(new URL("./modules.worker.ts", import.meta.url), { type: "module" });
    const close = () => {
      signal?.removeEventListener("abort", cancel);
      worker.terminate();
    };
    const cancel = () => {
      close();
      reject(signal?.reason);
    };
    signal?.addEventListener("abort", cancel, { once: true });
    worker.onmessage = ({ data }) => {
      close();
      data.error ? reject(Error(data.error)) : resolve(data);
    };
    worker.onerror = (e) => {
      close();
      reject(Error(e.message));
    };
    const send = (input: object) => worker.postMessage({ ...input, port, source }, port ? [port] : []);
    try {
      send(assets);
    } catch (error) {
      if (error instanceof DOMException && error.name === "DataCloneError" && !byUrl) {
        try {
          send(urls);
          return;
        } catch (retry) {
          error = retry;
        }
      }
      close();
      reject(error);
    }
  });
}
