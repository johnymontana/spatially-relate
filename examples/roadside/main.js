const worker = new Worker(new URL("./worker.js", import.meta.url), {type: "module"});
const select = id => document.getElementById(id);
function state(busy, text) {
  select("run").disabled = busy;
  select("stop").disabled = !busy;
  select("report").textContent = text;
}
select("run").onclick = () => {
  state(true, "Joining…");
  worker.postMessage({base: document.baseURI, geometry: select("geometry").checked});
};
select("stop").onclick = () => worker.postMessage({cancel: true});
worker.onerror = error => state(false, error.message);
worker.onmessage = ({data}) => {
  if (data.error) return state(false, data.error);
  const {page, sizes, warnings, resultBytes} = data;
  const groups = page.keys.map(() => []);
  page.targets.forEach((target, i) => groups[target].push(page.sources[i] + " " + page.distanceM[i].toFixed(1) + " m"));
  state(false, [
    page.keys.length + " buildings · " + page.targets.length + " associations",
    ...groups.map((group, i) => page.keys[i] + " — " + group.join(", ")),
    "", ...sizes.map(s => s.name + " — planned " + s.planned + " B, read " + s.actual + " B"),
    "Transferred buffers — " + resultBytes + " B", ...warnings
  ].join("\n"));
};
