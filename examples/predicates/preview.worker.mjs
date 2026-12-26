import {openSpatial} from "@johnymontana/spatially-relate";
import {preview} from "./preview.mjs";

self.onmessage = async ({data:{left, right, options}}) => {
  try {
    const report = await preview(openSpatial, left, right, options);
    self.postMessage({report, warning:report.dense ? "Dense result. Filter or reduce the sample." : null});
  } catch (error) {
    self.postMessage({error:error.message});
  }
};
