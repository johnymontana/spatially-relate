import { isSpatialOntology, spatialOntology, storeOntology } from "./ontology/index.js";

export function execute(db, query, params, readOnly = false) {
  const result = JSON.parse(db.execute(query, params == null ? null : JSON.stringify(params), { readOnly }));
  if (result.error) throw new Error(result.error);
  return result;
}

export function readOntology(db) {
  const value = execute(db, "CALL db.ontology.get('json')", null, true).rows[0].ontology;
  return value == null ? null : JSON.parse(value);
}

// A Relate store holds one document. A user-supplied document wins, including
// one set via Cypher after opening. Never apply constraints to uploaded data.
export function syncOntology(db, profile = "workspace", refresh = false, options = {}) {
  const current = readOntology(db);
  if (current && (!refresh || !isSpatialOntology(current))) return current;
  let document = profile === "workspace" || refresh
    ? storeOntology(db, profile, options) : spatialOntology(profile);
  // A new database starts with the vocabulary, then specializes to the
  // data actually imported (including arbitrary user labels).
  if (!Object.keys(document.nodes).length) document = spatialOntology(profile);
  execute(db, "CALL db.ontology.set($doc)", { doc: JSON.stringify(document) });
  return readOntology(db);
}
