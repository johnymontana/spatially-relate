import { openSpatial } from "@johnymontana/spatially-relate";
import { drawMap } from "./map.js";

const $ = (id) => document.getElementById(id);
const queries = {
  buildings: `MATCH (b:Building)
OPTIONAL MATCH (b)-[:WITHIN]->(z:Zoning)
RETURN b.key AS id, b.name AS building,
       z.zone AS zone, b.floors AS floors
ORDER BY floors DESC`,
  tallest: `MATCH (z:Zoning)
OPTIONAL MATCH (b:Building)-[:WITHIN]->(z)
RETURN z.zone AS zone, count(b) AS buildings,
       max(b.floors) AS floors
ORDER BY zone`,
};

async function fixture(name) {
  const response = await fetch(new URL("../../fixtures/" + name, import.meta.url));
  if (!response.ok) throw new Error(name + " is unavailable. Serve the repository root.");
  return new File([await response.blob()], name);
}

// Both databases get identical input. The join runs independently in each.
const stores = {};
let active = "a";
let buildings, zoning;
async function load() {
  const store = await openSpatial();
  await store.run("geo-import", { label: "Building" }, buildings);
  await store.run("geo-import", { label: "Zoning" }, zoning);
  return store;
}

const join = (store) => store.run("geo-enrich", {
  from: "Building", to: "Zoning", predicate: "within",
});

function displayRows({ columns, rows }) {
  const table = $("rows");
  table.replaceChildren();
  const head = table.createTHead().insertRow();
  for (const name of columns) {
    const cell = document.createElement("th");
    cell.textContent = name === "id" ? "ID" : name;
    head.append(cell);
  }
  const body = table.createTBody();
  for (const row of rows) {
    const line = body.insertRow();
    for (const name of columns) line.insertCell().textContent = row[name] ?? "—";
  }
}

function displayOntology({ nodes, relationships }) {
  const panel = $("definitions");
  panel.replaceChildren();
  for (const [id, entry] of Object.entries({ ...nodes, ...relationships })) {
    const section = document.createElement("details");
    const summary = document.createElement("summary");
    summary.textContent = entry.type
      ? `${entry.from.node} → ${entry.type} → ${entry.to.node}` : id;
    const description = document.createElement("p");
    description.textContent = entry.description;
    const fields = document.createElement("dl");
    for (const [key, field] of Object.entries(entry.properties ?? {})) {
      const term = document.createElement("dt");
      term.textContent = key + " · " + field.type;
      const meaning = document.createElement("dd");
      meaning.textContent = field.description;
      fields.append(term, meaning);
    }
    section.append(summary, description, fields);
    panel.append(section);
  }
}

async function render() {
  const store = stores[active];
  const features = await store.query(queries.buildings);
  const zones = await store.run("geo-export", { label: "Zoning", format: "geojson" });
  const blocks = await store.run("geo-export", { label: "Building", format: "geojson" });
  const ontology = await store.getOntology();
  drawMap($("map"), JSON.parse(zones.out), JSON.parse(blocks.out), features.rows);
  displayOntology(ontology);

  const query = queries[$("question").value];
  $("cypher").textContent = query;
  displayRows(query === queries.buildings ? features : await store.query(query));
  const links = features.rows.filter((row) => row.zone != null).length;
  $("status").textContent = links + " WITHIN links";
  $("join").textContent = links ? "Reset links" : "Create links";
  for (const id of ["a", "b"]) $(id).ariaPressed = String(id === active);
  $("export").onclick = () => download("buildings.geojson", blocks.out, "application/geo+json");
  $("json").onclick = () => download("ontology.json", JSON.stringify(ontology, null, 2), "application/json");
  $("join").onclick = () => update(async () => {
    if (links) {
      // Recreate just this sample database, keeping the other untouched.
      stores[active] = await load();
      await store.close();
    } else {
      await join(store);
    }
  });
}

function download(name, text, type) {
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([text], { type }));
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 1000);
}

async function update(operation) {
  const controls = document.querySelectorAll("button, select");
  for (const el of controls) el.disabled = true;
  try {
    await operation?.();
    await render();
    for (const el of controls) el.disabled = false;
  } catch (error) {
    $("status").className = "error";
    $("status").textContent = error.message;
  }
}

for (const id of ["a", "b"]) $(id).onclick = () => update(() => { active = id; });
$("question").onchange = () => update();
for (const id of ["results", "schema"]) {
  $(id).onclick = () => {
    $("results").ariaPressed = String(id === "results");
    $("schema").ariaPressed = String(id === "schema");
    $("query").hidden = id !== "results";
    $("ontology").hidden = id !== "schema";
  };
}

update(async () => {
  [buildings, zoning] = await Promise.all([
    fixture("downtown-buildings.geojson"), fixture("downtown-zoning.geojson"),
  ]);
  stores.a = await load();
  stores.b = await load();
  await join(stores.a);
});
