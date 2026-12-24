// Copy the shared spatial bridge into Vite's source tree before dev/build.
import { cpSync, mkdirSync, writeFileSync } from "node:fs";
import { spatialOntology } from "../../browser/ontology/index.js";
// The guide worker imports the public package, including the generated flag table.
import "../../browser/scripts/build.mjs";
import { pkg } from "../../browser/scripts/bridge.mjs";

cpSync(pkg, new URL("../src/gen/", import.meta.url), { recursive: true });
console.log("relate-geo-web bridge ready in web/src/gen/");

// The standalone Quarto page loads this pack without the app worker.
const live = new URL("../public/ontologies/", import.meta.url);
mkdirSync(live, { recursive: true });
writeFileSync(new URL("fixtures.json", live), JSON.stringify(spatialOntology("fixtures")));
