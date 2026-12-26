// Bounded read-only planner for complete, managed partitions.
// Accept a SpatialStore or the read-only Relate CLI adapter.
const keyOf = ({ owner, operation, partition }) => JSON.stringify([owner, operation, partition]);
const scopes = `MATCH (d:GeoDerivation)
  RETURN d.key AS key,d.revision AS revision,d.stale AS stale,d.dependencies AS dependencies,
         d.descriptor AS descriptor,d.facts AS facts ORDER BY d.key LIMIT 129`;
const history = `MATCH (r:GeoImportRun)
  WHERE r.tool='geo-enrich' AND r.status='complete' AND r.written > 0
  RETURN r.key AS run,r.args AS args,r.toolVersion AS version ORDER BY r.key LIMIT 1025`;
const manual = `MATCH (a)-[r]->(b)
  WHERE type(r) <> 'GEO_ASSERTION' AND (a.key=$source OR b.key=$source)
  RETURN a.key AS src,b.key AS dst,type(r) AS predicate LIMIT 129`;
const live = `MATCH ()-[r:GEO_ASSERTION]->() RETURN r.key AS key LIMIT 8193`;

async function bounded(store, query, max, params) {
  const { rows } = await store.query(query, params);
  if (rows.length > max) throw Error("Lineage limit exceeded (" + max + "). Partition this store first.");
  return rows;
}

function publicationRuns(rows) {
  const runs = new Map();
  for (const { run, args, version } of rows) {
    const raw = JSON.parse(args).scope;
    if (!raw) continue;
    const scope = JSON.parse(raw);
    const key = keyOf(scope);
    const revision = scope.expectedRevision + 1;
    const before = runs.get(key);
    if (before?.revision === revision) throw Error("Conflicting run revisions for " + key);
    if (!before || before.revision < revision) runs.set(key, { run, version, revision });
  }
  return runs;
}

// Schedule the reverse closure in topological order. A parent publication may
// invalidate a child and increment its revision. Read it again before writing.
export function schedule(records, roots, diff) {
  const byKey = new Map(records.map(d => [d.key, d]));
  if (records.length > 128 || records.length !== byKey.size) throw Error("Too many or duplicate scopes");
  const blocked = new Set();
  const impacted = new Set(roots);
  if (diff) {
    if (byKey.get(diff.scope)?.revision !== diff.previous) blocked.add("Revision conflict " + diff.scope);
    for (const key of diff.staleScopes) impacted.add(key);
  }
  for (const key of impacted) {
    if (!byKey.has(key)) blocked.add("Missing scope " + key);
    for (const d of records) if (d.dependencies.includes(key)) impacted.add(d.key);
  }
  const order = [];
  const visiting = new Set(), done = new Set();
  function visit(key) {
    if (visiting.has(key)) return blocked.add("Dependency cycle " + key);
    if (done.has(key)) return;
    const record = byKey.get(key);
    if (!record) return blocked.add("Missing dependency " + key);
    visiting.add(key);
    for (const parent of record.dependencies) visit(parent);
    if (record.problem) blocked.add(record.problem);
    if (!impacted.has(key) && record.stale) blocked.add("Stale input " + key);
    visiting.delete(key);
    done.add(key);
    if (impacted.has(key)) {
      order.push({ key, impact: roots.includes(key) ? "direct" : "indirect",
        observedRevision: record.revision, stale: record.stale, dependencies: record.dependencies });
    }
  }
  for (const key of [...impacted].sort()) visit(key);
  return { blocked: [...blocked], order: blocked.size ? [] : order };
}

export async function explain(store, { source, assertion, diff }) {
  if (!source && !assertion && !diff) throw Error("Supply a source, assertion or dry-run diff");
  const records = await bounded(store, scopes, 128);
  const runs = publicationRuns(await bounded(store, history, 1024));
  const ids = (await bounded(store, live, 8192)).map(row => row.key);
  const keys = new Set(ids);
  if (keys.size !== ids.length) throw Error("Duplicate live assertion");
  const affected = new Set(diff?.affectedKeys ?? []);
  if (source) affected.add(source);
  const roots = new Set();
  const matches = [];
  for (const record of records) {
    const { key, stale, revision } = record;
    const descriptor = JSON.parse(record.descriptor);
    const { scope, predicate, from, to, bbox } = descriptor;
    const publication = runs.get(key) ?? null;
    if (keyOf(scope) !== key || !scope.complete || !Number.isSafeInteger(revision) ||
        (publication && (publication.revision > revision || (!stale && publication.revision !== revision)))) {
      record.problem = "Revision or identity conflict " + key;
    }
    const facts = Object.entries(JSON.parse(record.facts));
    for (const [id, fact] of facts) {
      const present = keys.delete(id);
      if (!present) record.problem = "Missing live assertion " + id;
      const selected = assertion ? id === assertion : affected.has(fact.from) || affected.has(fact.to);
      if (!selected || (diff && key !== diff.scope)) continue;
      roots.add(key);
      matches.push({ assertion: id, present, key, from, to, fact, predicate, revision, stale,
        publication, datasets: scope.datasets, parameters: scope.parameters, extent: bbox,
        dependencies: record.dependencies });
    }
    // Never send the full assertion snapshot or run arguments to the UI.
    delete record.facts;
    delete record.descriptor;
  }
  if (keys.size) throw Error("Unowned assertions found");
  if (assertion && !matches.length) throw Error("Unknown assertion");
  // Include new pairs and an empty replacement, even without an old live match.
  if (diff && diff.previous !== diff.revision) roots.add(diff.scope);
  if (diff && diff.previous === diff.revision) roots.clear();
  const unmanaged = source ? await bounded(store, manual, 128, { source }) : [];
  const after = await bounded(store, scopes, 128);
  if (JSON.stringify(records.map(r => [r.key, r.revision])) !==
      JSON.stringify(after.map(r => [r.key, r.revision]))) throw Error("Concurrent revision change. Retry.");
  return { matches, unmanaged, affectedKeys: [...affected], ...schedule(records, [...roots], diff) };
}
