import { colors, kinds, symbol } from "./icons";
import type { Kind } from "./model";
import { layers, type Layer, type Settings, type recipe } from "./recipe";

const el = (id: string) => document.getElementById(id)!;
const select = (id: string) => el(id) as HTMLSelectElement;
const input = (id: string) => el(id) as HTMLInputElement;
const enabled = (id: string) => input(id).checked;
const number = (id: string) => Number(select(id).value);
const keys = Object.keys(layers) as Layer[];
const categories: Kind[] = ["cafe", "food", "shop", "park", "other"];
const layerIcons: Record<Layer, Kind> = {
  Place: "cafe",
  Address: "address",
  Building: "building",
  Stop: "stop",
  GreenSpace: "green",
  Junction: "junction",
  Parcel: "parcel",
};
const descriptions: Record<Layer, string> = {
  Place: "Points of interest",
  Address: "Street address points",
  Building: "Building footprints",
  Stop: "Stations and stops",
  GreenSpace: "Park and garden boundaries",
  Junction: "Junctions and directed streets",
  Parcel: "Land records, Wisconsin only",
};

// The layers whose features are polygons.
const areas: Layer[] = ["Building", "GreenSpace", "Parcel"];

const presets: Record<string, Partial<Settings> & { layers: Layer[] }> = {
  nearby: { layers: ["Place"], near: true },
  transit: { layers: ["Place", "Stop"], nearest: true },
  footprints: { layers: ["Address", "Building"], topology: "within" },
  parks: { layers: ["Building", "GreenSpace"], near: true, geometry: true },
  // Most of the places lie on some parcel, so most of the parcels are needed.
  land: { layers: ["Place", "Parcel"], topology: "within", limit: 200 },
  lots: { layers: ["Parcel"], topology: "touches", metrics: true, limit: 120 },
  grid: { layers: ["Place"], cells: true },
  mesh: { layers: ["Junction"], mesh: "delaunay" },
  route: { layers: ["Junction"], path: true },
  reach: { layers: ["Junction"], reach: true, weight: "time", band: 300 },
  facility: {
    layers: ["Place", "Stop", "Junction"],
    facility: true,
    k: 1,
    profile: "bike",
    weight: "time",
  },
};

export function controls(onchange: () => void) {
  const panel = el("settings");
  const picker = select("preset");
  const from = select("from"),
    to = select("to");
  const distance = select("distance"),
    radius = select("radius");
  for (const option of distance.options) radius.add(new Option(option.value + " m", option.value));
  const list = el("layer-list");
  for (const key of keys) {
    const icon = layerIcons[key];
    const row = document.createElement("label");
    row.className = "layer";
    row.innerHTML = `<i style="color:${colors[icon]}">${symbol(icon)}</i><span>${layers[key]}<small>${descriptions[key]}</small></span><output id="count-${key}"></output><input id="${key}" aria-label="${layers[key]}" type="checkbox" role="switch">`;
    list.append(row);
    if (key === "Place") {
      const filters = document.createElement("div");
      filters.id = "filters";
      for (const kind of categories) {
        filters.insertAdjacentHTML(
          "beforeend",
          `<label style="--color:${colors[kind]}"><input id="${kind}" type="checkbox">${kinds[kind]}</label>`,
        );
      }
      list.append(filters);
    }
  }

  function open(tab?: "layers" | "processing") {
    panel.hidden = !tab;
    for (const id of ["layers", "processing"]) {
      el(id).setAttribute("aria-expanded", String(tab === id));
      el(id === "layers" ? "data-tab" : "operations-tab").setAttribute(
        "aria-pressed",
        String(tab === id),
      );
    }
    el("data-panel").hidden = tab !== "layers";
    el("operations-panel").hidden = tab !== "processing";
    el("settings-scroll").scrollTop = 0;
    if (tab) picker.focus({ preventScroll: true });
  }
  for (const id of ["layers", "processing"] as const) {
    el(id).onclick = () => open(el(id).getAttribute("aria-expanded") === "true" ? undefined : id);
  }
  el("data-tab").onclick = () => open("layers");
  el("operations-tab").onclick = el("configure").onclick = () => open("processing");
  const close = () => {
    if (panel.hidden) return;
    el(el("data-panel").hidden ? "processing" : "layers").focus({ preventScroll: true });
    open();
  };
  el("done").onclick = close;
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") close();
  });
  document.addEventListener("pointerdown", (e) => {
    if (!panel.hidden && !(e.target as Element).closest("#settings,.menu")) open();
  });

  const selected = () => keys.filter(enabled);
  function targets(a = from.value, b = to.value) {
    const active = selected();
    for (const dropdown of [from, to])
      dropdown.replaceChildren(...active.map((key) => new Option(layers[key], key)));
    from.value = active.find((key) => key === a) ?? active[0];
    to.value = active.find((key) => key === b) ?? from.value;
    for (const key of keys) input(key).disabled = active.length === 1 && enabled(key);
  }
  function bands() {
    const time = select("weight").value === "time";
    const amounts = time ? [60, 120, 180, 300, 600] : [100, 200, 300, 500, 750, 1000];
    select("band").replaceChildren(
      ...amounts.map((n) => new Option(time ? n / 60 + " min" : n + " m", String(n))),
    );
    select("band").value = time ? "300" : "500";
  }
  function sync() {
    const active = selected();
    const streets = active.includes("Junction");
    const features = streets && from.value !== "Junction";
    const facilities = features && to.value !== "Junction" && to.value !== from.value;
    el("streets").hidden = streets;
    el("routing").hidden = !streets;
    el("feature-routing").hidden = !features;
    input("facility").disabled = !facilities;
    el("routing-help").textContent = !features
      ? "Choose a non-street From layer to snap features and compare journeys."
      : !facilities
        ? "Choose two different non-street layers for nearest facilities."
        : "Network distances compare the From features. Facilities are on the To layer.";
    if (!streets) input("reach").checked = input("path").checked = false;
    if (!features) input("snap").checked = input("matrix").checked = false;
    if (!facilities) input("facility").checked = false;
    el("filters").hidden = !enabled("Place");
    const chosen = categories.filter(enabled);
    for (const key of categories) input(key).disabled = chosen.length === 1 && enabled(key);
    el("layers").querySelector("b")!.textContent = String(active.length);
    distance.parentElement!.hidden = !enabled("near");
    const summary = el("operation");
    summary.hidden = enabled("near");
    const labels = [
      enabled("near") && "Near · " + number("distance") + " m",
      enabled("nearest") && number("k") + " nearest",
      select("topology").value,
      enabled("cells") && "H3 · level " + number("res"),
      select("mesh").value,
      enabled("path") && "Shortest path",
      enabled("reach") && select("band").selectedOptions[0].text + " reach",
      enabled("snap") && "Street snap",
      enabled("matrix") && "Network distance",
      enabled("facility") && "Nearest facilities",
    ].filter(Boolean);
    const count = labels.length;
    el("processing").querySelector("b")!.textContent = String(count);
    summary.textContent = count > 1 ? count + " operations" : String(labels[0] || "Layers only");
    summary.title = labels.join(", ");
    const polygonPair = [from.value, to.value].every((v) => areas.includes(v as Layer));
    input("metrics").parentElement!.hidden = !polygonPair || !select("topology").value;
    select("tolerance").parentElement!.hidden =
      select("topology").value !== "touches" &&
      (!enabled("metrics") || input("metrics").parentElement!.hidden);
    select("origin").parentElement!.hidden = !enabled("path") && !enabled("reach");
    select("destination").parentElement!.hidden = !enabled("path");
    input("any").disabled = !(enabled("matrix") || enabled("snap") || enabled("facility"));
    radius.disabled = !enabled("near");
    select("res").disabled = !enabled("cells");
    select("band").disabled = !enabled("reach");
    select("k").disabled = !(enabled("nearest") || enabled("matrix") || enabled("facility"));
    select("snapLimit").disabled = !(enabled("matrix") || enabled("snap") || enabled("facility"));
    const area = [from.value, to.value].some((v) => areas.includes(v as Layer));
    el("measure").hidden = !area || !enabled("near");
    input("directed").parentElement!.hidden =
      from.value !== to.value ||
      !(
        enabled("near") ||
        ["intersects", "touches", "overlaps", "crosses", "equals"].includes(select("topology").value)
      );
  }

  function preset(name: string) {
    picker.value = name;
    const p = presets[name];
    for (const key of keys) input(key).checked = p.layers.includes(key);
    for (const key of categories) input(key).checked = key !== "other";
    for (const key of [
      "near",
      "nearest",
      "geometry",
      "directed",
      "any",
      "metrics",
      "cells",
      "snap",
      "matrix",
      "facility",
      "reach",
      "path",
    ] as const)
      input(key).checked = !!p[key];
    distance.value = radius.value = "125";
    select("limit").value = String(p.limit ?? 40);
    select("k").value = String(p.k ?? 2);
    select("mesh").value = p.mesh ?? "";
    select("topology").value = p.topology ?? "";
    select("weight").value = p.weight ?? "distance";
    select("profile").value = p.profile ?? "walk";
    select("snapLimit").value = "250";
    select("tolerance").value = "0.05";
    select("origin").value = select("destination").value = "";
    select("res").value = "9";
    bands();
    targets(p.layers[0], p.layers[1] ?? p.layers[0]);
    sync();
  }
  preset("nearby");
  function change(id: string) {
    if (id === "preset") preset(picker.value);
    else {
      picker.value = "custom";
      if (id === "weight") bands();
      if (id === "radius") distance.value = radius.value;
      if (id === "distance") radius.value = distance.value;
      if (keys.includes(id as Layer)) {
        const second = selected().length === 2 && enabled(id);
        if (second && from.value === "Junction") targets(id, "Junction");
        else targets(from.value, second ? id : to.value);
      }
      sync();
    }
    onchange();
  }
  el("streets").onclick = () => {
    input("Junction").checked = true;
    change("Junction");
    el("profile").focus({ preventScroll: true });
    el("settings-scroll").scrollTop = el("routing").offsetTop - 68;
  };
  panel.onchange = (event) => change((event.target as HTMLElement).id);
  distance.onchange = () => change("distance");

  function read(): Settings {
    return {
      layers: selected(),
      limit: number("limit"),
      kinds: categories.filter(enabled),
      from: from.value as Layer,
      to: to.value as Layer,
      near: enabled("near"),
      distance: number("distance"),
      geometry: enabled("geometry") && !el("measure").hidden,
      directed: enabled("directed"),
      nearest: enabled("nearest"),
      k: number("k"),
      metrics: enabled("metrics") && !input("metrics").parentElement!.hidden,
      tolerance: select("tolerance").value,
      topology: select("topology").value,
      mesh: select("mesh").value,
      cells: enabled("cells"),
      res: number("res"),
      snap: enabled("snap"),
      matrix: enabled("matrix"),
      facility: enabled("facility"),
      profile: select("profile").value as Settings["profile"],
      weight: select("weight").value as Settings["weight"],
      origin: select("origin").value,
      destination: select("destination").value,
      any: enabled("any"),
      snapLimit: number("snapLimit"),
      reach: enabled("reach"),
      band: number("band"),
      path: enabled("path"),
    };
  }
  function endpoints(choices: Awaited<ReturnType<typeof recipe>>["choices"]) {
    for (const key of ["origin", "destination"] as const) {
      const dropdown = select(key);
      const old = dropdown.value;
      const available = (key === "origin" ? choices?.starts : choices?.ends) ?? [];
      const options = available
        .map((p) => new Option(p.name, p.id))
        .sort((a, b) => a.text.localeCompare(b.text));
      const chosen = available.find((p) => p.id === choices?.[key]);
      dropdown.replaceChildren(new Option("Auto" + (chosen ? " · " + chosen.name : ""), ""), ...options);
      dropdown.disabled = !options.length;
      if (options.some((o) => o.value === old)) dropdown.value = old;
    }
  }
  function counts(values: Map<Layer, number>, available = values) {
    for (const key of keys) {
      const total = available.get(key) ?? 0,
        shown = values.get(key) ?? 0;
      el("count-" + key).textContent =
        shown < total ? shown + " / " + total : (values.get(key)?.toString() ?? "");
    }
  }
  return {
    read,
    counts,
    endpoints,
    reset: () => {
      open();
      preset("nearby");
    },
  };
}
