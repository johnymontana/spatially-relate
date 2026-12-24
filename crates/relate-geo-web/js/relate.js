// Test helper: an initialised in-memory `@relate/relate-wasm` handle.
// wasm-bindgen copies this file into its test-runner temp dir and loads
// it with require(), so it must stay free of top-level await; the
// package is resolved from the process working directory (the crate
// root, where `wasm-pack test --node` runs). `init()` fetches the .wasm
// over HTTP, which Node cannot do for a file URL, so the module is read
// from disk and initialised synchronously.
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";

const require = createRequire(`${process.cwd()}/`);
const relate = require("@relate/relate-wasm");
relate.initSync({
  module: new WebAssembly.Module(readFileSync(require.resolve("@relate/relate-wasm/relate_bg.wasm"))),
});

export function memoryDb() {
  return new relate.RelateDb();
}

// Test helper: one HTTP server on 127.0.0.1 that serves `bytes` at any
// path, honouring `Range` requests the way an S3 endpoint does (a 206
// with `Content-Range`; a suffix range `bytes=-N` included). Returns a
// promise of `{ url, close }`.
import http from "node:http";

export function serveBytes(bytes) {
  return new Promise((resolve) => {
    const server = http.createServer((req, res) => {
      const range = /^bytes=(\d*)-(\d*)$/.exec(req.headers.range || "");
      if (!range) {
        res.writeHead(200, { "Content-Length": bytes.length });
        res.end(bytes);
        return;
      }
      let [start, end] = [range[1], range[2]];
      if (start === "") {
        start = Math.max(0, bytes.length - Number(end || 0));
        end = bytes.length - 1;
      } else {
        start = Number(start);
        end = end === "" ? bytes.length - 1 : Math.min(Number(end), bytes.length - 1);
      }
      res.writeHead(206, {
        "Content-Range": `bytes ${start}-${end}/${bytes.length}`,
        "Content-Length": end - start + 1,
        "Accept-Ranges": "bytes",
      });
      res.end(bytes.subarray(start, end + 1));
    });
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      resolve({
        url: `http://127.0.0.1:${port}/fixture`,
        close: () => server.close(),
      });
    });
  });
}
