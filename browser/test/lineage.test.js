import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync as read } from "node:fs";
import { openSpatial } from "../index.js";
import { explain, schedule } from "../../examples/refresh/lineage.mjs";

test("the bounded planner fails closed on cycles, gaps and conflicting revisions", () => {
  const a = { key:"join", dependencies:[], revision:2 };
  const b = { key:"work", dependencies:["join"], revision:1 };
  assert.match(schedule([b], ["work"]).blocked[0], /Missing/);
  assert.match(schedule([{...a, dependencies:["work"]}, b], ["join"]).blocked[0], /cycle/);
  assert.match(schedule([a,b], ["join"], {scope:"join",previous:1,staleScopes:[]}).blocked[0], /conflict/);
  assert.deepEqual(schedule([{...a, stale:true}, b], ["work"]).order, []);
  assert.throws(() => schedule(Array(129).fill(a), ["join"]), /Too many/);
});

test("a moved building changes the inspection list and its publication in order", async t => {
  const db = await openSpatial({
    relateWasm: read(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
    spatialWasm: read(new URL("../generated/relate_geo_web_bg.wasm", import.meta.url))
  });
  t.after(() => db.close());
  await db.query(`CREATE (a:Building {key:'hall',geom:'POINT(0 0)'}),
    (b:Building {key:'shed',geom:'POINT(1 1)'}),(s:Stop {key:'S',geom:'POINT(0 0)'}),
    (a)-[:NEAR]->(s)`);
  const flags = {from:"Building",to:"Stop"};
  const join = {...flags, predicate:"dwithin",geometry:true,"distance-m":10};
  const scope = (operation, expectedRevision, dependencies = [], owner = "dispatch") => ({
    owner, operation, partition:"west",version:"1",parameters:"10m v1",dependencies,
    datasets:{survey:expectedRevision ? "new" : "old"}, complete:true, expectedRevision,
    fromCount: operation === "join" ? 2 : 1, toCount:1, ...(operation === "join" ? {} : {factCount:1})
  });
  const written = await db.reconcile(join, scope("join",0));
  const id = written.details.diff.scope;
  const fact = (from, predicate) => [{from,to:"S",predicate,evidence:{review:"approved"}}];
  const list = await db.reconcile(flags, scope("list",0,[id]),fact("hall","INSPECT"));
  const work = list.details.diff.scope;
  const pub = await db.reconcile(flags, scope("publish",0,[work]),fact("hall","PUBLISHED"));
  const sheet = pub.details.diff.scope;
  await db.reconcile(flags, scope("note",0,[],"other"),fact("shed","NOTED"));
  await db.query(`MATCH (a:Building {key:'hall'}),(b:Building {key:'shed'})
    SET a.geom='POINT(1 1)',b.geom='POINT(0 0)'`);
  const before = () => db.query("MATCH (n:GeoDerivation) RETURN n.key,n.stale,n.revision ORDER BY n.key");
  const start = (await before()).rows;
  const preview = await db.reconcile({...join,"dry-run":true},scope("join",1));
  const diff = preview.details.diff;
  const plan = await explain(db, {source:"hall",diff});
  assert.deepEqual(plan.blocked, []);
  assert.deepEqual(plan.order.map(r => [r.key,r.impact]), [[id,"direct"],[work,"indirect"],[sheet,"indirect"]]);
  assert.deepEqual(plan.unmanaged, [{src:"hall",dst:"S",predicate:"NEAR"}]);
  assert.equal(plan.matches[0].publication.run, written.run);
  assert.equal(plan.matches[0].datasets.survey,"old");
  const reviewed = (await explain(db, {source:"hall"})).matches.find(m => m.key === work);
  assert.equal((await explain(db, {assertion:reviewed.assertion})).matches[0].fact.evidence.review,"approved");
  assert.deepEqual((await before()).rows,start);
  const recipes = new Map([[id,[join,"join",[]]],[work,[flags,"list",[id],"INSPECT"]],
    [sheet,[flags,"publish",[work],"PUBLISHED"]]]);
  for (const item of plan.order) {
    const [command, name, deps, predicate] = recipes.get(item.key);
    const state = await db.query("MATCH (n:GeoDerivation {key:$key}) RETURN n.revision AS rev", {key:item.key});
    const revision = state.rows[0].rev;
    if (predicate) {
      await assert.rejects(db.reconcile(command,scope(name,1,deps),fact("hall",predicate)),/stale writer/);
      const upstream = await db.query("MATCH (a)-[r:GEO_ASSERTION]->() WHERE r.scope=$key RETURN a.key AS id",
        {key:deps[0]});
      await db.reconcile(command,scope(name,revision,deps),fact(upstream.rows[0].id,predicate));
    } else await db.reconcile(command,scope(name,revision));
  }
  const final = await explain(db, {source:"shed"});
  assert.equal(final.matches.length,4);
  assert.equal(final.matches.filter(m => m.stale || m.fact.from !== "shed").length,0);
  assert.equal(final.matches.find(m => m.fact.predicate === "NOTED").revision,1);
  assert.ok((await explain(db, {diff})).blocked.length);
});
