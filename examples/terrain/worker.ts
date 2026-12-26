// Dedicated module worker. The consumer needs only the raster subpath.
import { openRaster, registration, cropGrid, planWindows, terrariumReader, type Band } from "@johnymontana/spatially-relate/raster";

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
  const band:Band = {...ground.band, width:4, height:2};
  const reader = terrariumReader(band, {
    tileSize:2, encoding:"terrarium", stride:4,
    read: window => ({...window, datum:"D",
      bytes:Uint8Array.from(Array(4).fill([128,window.x,0,255]).flat())}),
  });
  const seam = await (await openRaster(band,reader)).points({
    frame:"yard", points:[[1.5,0]], method:"bilinear",
  });
  const stations = [900.8498630360483,900.8498630360485];
  const query = {
    frame:"yard",datum:"D",maxRays:2,toleranceM:0.1,maxGapM:1,
    observers:stations.map(stationM=>({stationM,deck:[0,2,0] as const,
      eyeHeightM:2,headingDeg:90,fovDeg:90,rangeM:10})),
    targets:["a","b"].map(id=>({id,points:[[4,2,5] as const]})),
  };
  const first = await ground.visibility(query);
  const last = await ground.visibility({...query,offset:first.nextStation!});
  const rows = [...first.rows,...last.rows];
  const {atlas} = planWindows(band, {type:"Polygon",frame:"yard",
    coordinates:[[[0,0],[2,0],[2,1],[0,1],[0,0]]]}, {blockWidth:2,blockHeight:2});
  const residuals = registration(cropGrid(band,atlas!),{frame:"yard",
    controls:[{id:"origin",observed:[0,0],reference:[0,0]}]});
  return {
    joined:rows.filter(r=>stations[r.observerIndex]===r.stationM).length,
    seam:seam.values[0], seamCoverage:seam.coverage, reads:seam.usage.reads, rmse:residuals.rmse,
    sampledMetres: profile.validMetres[1],
    coverage: profile.coverage,
    slopes,
    decodedBytes: profile.usage.decodedBytes,
    peakCacheBytes: profile.usage.peakCacheBytes,
  };
}

sample().then(report => postMessage(report), error => postMessage({ error: String(error) }));
