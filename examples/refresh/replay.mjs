// Pass a function opening a new in-memory SpatialStore each time.
// The caller supplies the two complete snapshots from snapshots.json.
export async function replay(open, inputs, { budgets = false } = {}) {
  function check(ok, why) {
    if (!ok) throw Error(why);
  }
  async function rejected(promise, expected) {
    try {
      await promise;
    } catch (error) {
      if (!String(error).includes(expected)) throw error;
      return;
    }
    throw Error("Expected a refusal for " + expected);
  }
  async function upload(db, edition, rows) {
    const csv = "name,lon,lat,edition\n" + rows.map(([key, lon]) =>
      [key, lon, 0, edition].join(",")).join("\n") + "\n";
    const result = await db.run("geo-import", { label: "Site", key: "name" },
      new File([csv], edition + ".csv"));
    check(result.status === "complete" && !result.skipped, result.message);
  }
  const join = { from: "Site", predicate: "dwithin", "distance-m": 100, props: ["distanceM"] };
  const scope = (map, expectedRevision, count, owner = "dispatch") => ({
    owner, operation: "near", partition: "west", version: "1", datasets: { map },
    parameters: "100m", complete: true, fromCount: count, toCount: count, expectedRevision,
  });
  async function publish(db, plan, preview = false) {
    const filter = plan.datasets.map === "old" ? "n.edition = 'old'" : "n.edition = 'new'";
    const run = await db.reconcile({
      ...join, "from-where": filter, "to-where": filter, "dry-run": preview,
    }, plan);
    check(run.status === (preview ? "dry-run" : "complete"), run.message);
    return run;
  }
  async function current(db, owner = "dispatch") {
    const { rows } = await db.query(`
      MATCH (a:Site)-[r:GEO_ASSERTION]->(b:Site), (d:GeoDerivation)
      WHERE d.key = $scope AND r.scope = d.key AND d.stale = false AND r.predicate = 'NEAR'
      RETURN a.key AS src, b.key AS dst, r.evidence AS evidence, d.descriptor AS manifest
      ORDER BY src, dst`, { scope: JSON.stringify([owner, "near", "west"]) });
    return rows.map(row => [row.src, row.dst, JSON.parse(row.evidence).distanceM,
      JSON.parse(row.manifest).scope.datasets.map]);
  }
  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  const pair = await open();
  try {
    await upload(pair, "old", inputs.old.slice(0, 2));
    await pair.run("geo-enrich", join);
    await upload(pair, "new", inputs.new.slice(0, 2));
    check((await pair.run("geo-enrich", join)).rowsSent === 0, "Moved point still eligible");
    const { rows } = await pair.query("MATCH ()-[r:NEAR]->() RETURN r.distanceM AS m");
    check(rows.length === 1 && rows[0].m.toFixed(2) === "55.66", "Missing legacy evidence");
  } finally {
    await pair.close();
  }

  const work = await open();
  try {
    await upload(work, "old", inputs.old);
    await work.run("geo-enrich", join);
    await publish(work, scope("old", 0, 8));
    await publish(work, scope("old", 0, 8, "survey"));
    const old = await current(work);
    check(old.length === 4, "Unexpected baseline");
    const plan = scope("new", 1, 7);
    await upload(work, "new", inputs.new.slice(0, 3));
    await rejected(publish(work, plan), "incomplete partition");
    await rejected(publish(work, { ...plan, complete: false }), "complete=true");
    check(same(await current(work), old), "Published a partial feed");
    await upload(work, "new", inputs.new);
    const preview = (await publish(work, plan, true)).details.diff;
    check(same(await current(work), old) && preview.removed === 2 && preview.updated === 1,
      "Unexpected preview");
    const diff = (await publish(work, plan)).details.diff;
    check(same(diff, preview) && diff.revision === 2, "Unexpected revision");
    await rejected(publish(work, plan), "stale writer");
    const retry = await publish(work, { ...plan, expectedRevision: 2 });
    check(retry.rowsSent === 0, "Retry changed the result");
    const now = await current(work);
    const clean = await open();
    try {
      await upload(clean, "new", inputs.new);
      await publish(clean, scope("new", 0, 7));
      check(same(now, await current(clean)), "Clean rebuild differs");
    } finally {
      await clean.close();
    }
    const empty = { ...scope("new", 2, 0), factCount: 0 };
    const retired = await work.reconcile({ from: "Site", to: "Site" }, empty, []);
    check(retired.status === "complete" && !(await current(work)).length, "Retirement failed");
    check(same(await current(work, "survey"), old), "Other owner changed");
    const legacy = await work.query("MATCH ()-[r:NEAR]->() RETURN count(r) AS n");
    check(legacy.rows[0].n === 4, "Replaced legacy evidence");

    if (budgets) {
      for (const [n, reason] of [[129, "too many assertions"], [90, "512 KiB"]]) {
        const dense = await open();
        try {
          await upload(dense, "new", Array.from({ length: n }, (_, i) => ["point-" + i, 0]));
          await rejected(publish(dense, scope("new", 0, n)), reason);
          check(!(await current(dense)).length, "Partial publication");
        } finally {
          await dense.close();
        }
      }
    }
    return { old, now, diff };
  } finally {
    await work.close();
  }
}
