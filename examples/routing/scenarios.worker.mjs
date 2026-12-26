import { openSpatial } from "@johnymontana/spatially-relate";
import { scenarios } from "./scenarios.mjs";

scenarios(() => openSpatial()).then(
  results => postMessage({ results }),
  error => postMessage({ error: error.message })
);
