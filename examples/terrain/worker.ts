// Dedicated module worker. The consumer needs only the raster subpath.
import { openRaster } from "@johnymontana/spatially-relate/raster";

async function sample() {
  // An analytic plane z = x + 2y, in local metres.
  const ground = await openRaster({
    frame: "yard", source: "analytic plane", layer: "ground", kind: "ground",
    width: 5, height: 5, pixel: "center", affine: [1, 0, 0, 0, 1, 0],
    units: "m", datum: "D",
  }, {
    readWindow({ x, y, width, height, signal }) {
      signal?.throwIfAborted();
      const data = Float32Array.from({ length: width * height },
        (_, i) => x + i % width + 2 * (y + Math.floor(i / width)));
      return { data };
    },
  });
  const profile = await ground.profile({
    frame: "yard", line: [[0, 2], [4, 2]], stepM: 1,
    offsetsM: [-1, 0, 1], method: "bilinear",
  }, { maxBytes: 200, cacheTiles: 4, tileSize: 2 });

  // Require a valid centre and both shoulders. Report unsupported spans
  // explicitly, leaving any response to cut slopes to the application.
  const slopes: (number | null)[] = [];
  for (let i = 0; i < profile.valid.length; i += 3) {
    const ok = profile.valid[i] && profile.valid[i + 1] && profile.valid[i + 2];
    slopes.push(ok ? (profile.values[i + 2] - profile.values[i]) / 2 : null);
  }
  return {
    sampledMetres: profile.validMetres[1],
    coverage: profile.coverage,
    slopes,
    decodedBytes: profile.usage.decodedBytes,
    peakCacheBytes: profile.usage.peakCacheBytes,
  };
}

sample().then(report => postMessage(report), error => postMessage({ error: String(error) }));
