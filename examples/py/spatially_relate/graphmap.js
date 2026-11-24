// The browser side of spatially_relate.GraphMap (an anywidget module).
//
// It draws what the Python side sends: node layers as GeoJSON, relationship
// layers as arcs (no geometry of their own) or paths (a stored line), all
// already in map degrees. A click writes the `selection` traitlet.
//
// MapLibre GL and deck.gl are loaded from public CDNs when a widget is
// first shown, at the versions the browser app in `web/` builds against.
// Nothing is bundled, so the widget needs the network.

const MAPLIBRE = "https://cdn.jsdelivr.net/npm/maplibre-gl@6.19.0/dist/maplibre-gl.mjs";
const MAPLIBRE_CSS = "https://cdn.jsdelivr.net/npm/maplibre-gl@6.19.0/dist/maplibre-gl.css";
// esm.sh's default build (target es2022) draws but never picks: deck.gl's
// picking pass comes back with no layer in it (seen in Chrome 158 with
// deck.gl 9.1 to 9.4). Its es2020 build picks correctly, so that is pinned.
const DECK_MAPLIBRE = "https://esm.sh/@deck.gl/maplibre@9.4.1?target=es2020";
const DECK_LAYERS = "https://esm.sh/@deck.gl/layers@9.4.1?target=es2020";

const HIGHLIGHT = [255, 0, 110];
const SHEET = "#f4f2ec";

let libraries; // one load per page, shared by every widget on it

function load() {
  libraries ??= Promise.all([import(MAPLIBRE), import(DECK_MAPLIBRE), import(DECK_LAYERS)]);
  libraries.catch(() => {
    libraries = undefined; // let a later cell try again
  });
  return libraries;
}

const id = (label, key) => `${label}\u0000${key}`;

/** The selection after a click on `picked` (a list of {label, key}). A
 * plain click replaces it; with `extend`, picked items are toggled. */
export function nextSelection(current, picked, extend) {
  if (!extend) return picked;
  const out = current.slice();
  for (const p of picked) {
    const at = out.findIndex((s) => s.label === p.label && s.key === p.key);
    if (at >= 0) out.splice(at, 1);
    else out.push(p);
  }
  return out;
}

function swatch(color) {
  const s = document.createElement("span");
  s.style.cssText =
    "display:inline-block;width:10px;height:10px;border-radius:2px;margin:0 4px 0 10px;vertical-align:baseline;" +
    `background:rgb(${color.join(",")})`;
  return s;
}

async function render({ model, el }) {
  const root = document.createElement("div");
  root.style.cssText = `position:relative;width:100%;height:${model.get("height")}px;background:${SHEET}`;
  const legend = document.createElement("div");
  legend.style.cssText = "font:12px/1.6 system-ui,sans-serif;color:#444;padding:2px 0";
  // The stylesheet goes inside the widget's own element, so it applies
  // whether the host renders the widget in the page or in a shadow root.
  const css = document.createElement("link");
  css.rel = "stylesheet";
  css.href = MAPLIBRE_CSS;
  el.append(css, root, legend);

  let maplibre, MapLibreOverlay, deck;
  try {
    const [m, o, l] = await load();
    maplibre = m.Map ? m : m.default;
    MapLibreOverlay = o.MapLibreOverlay;
    deck = l;
  } catch (error) {
    root.style.height = "auto";
    root.textContent =
      "GraphMap could not load MapLibre GL and deck.gl from their CDNs (it needs the network): " + error;
    return;
  }

  const blank = {
    version: 8,
    sources: {},
    layers: [{ id: "background", type: "background", paint: { "background-color": SHEET } }],
  };
  const style = () => (model.get("plan") || !model.get("basemap") ? blank : model.get("basemap"));

  const map = new maplibre.Map({
    container: root,
    style: style(),
    center: [0, 0],
    zoom: 1,
    attributionControl: { compact: true },
    // Shift-click extends the selection, so shift-drag must not start a
    // box zoom (it would swallow the click).
    boxZoom: false,
  });
  map.addControl(new maplibre.NavigationControl({ showCompass: false }), "top-left");
  map.addControl(new maplibre.ScaleControl({ unit: "metric" }), "bottom-left");

  // Whether the click in progress extends the selection. deck.gl hands its
  // click handler a gesture, not the DOM event, so the modifier keys are
  // read from the pointer event that starts it.
  let extend = false;
  root.addEventListener(
    "pointerdown",
    (e) => {
      extend = e.shiftKey || e.metaKey || e.ctrlKey;
    },
    true,
  );

  const overlay = new MapLibreOverlay({
    interleaved: false,
    layers: [],
    pickingRadius: 4,
    onClick: (info) => {
      let picked = [];
      if (info.object && info.layer) {
        if (info.layer.id.startsWith("node:")) {
          const p = info.object.properties;
          picked = [{ label: p.label, key: p.key }];
        } else {
          const d = info.object;
          picked = [
            { label: d.source_label, key: d.source },
            { label: d.target_label, key: d.target },
          ];
        }
      }
      model.set("selection", nextSelection(model.get("selection") || [], picked, extend));
      model.save_changes();
    },
    getCursor: ({ isHovering }) => (isHovering ? "pointer" : "grab"),
    getTooltip: ({ object, layer }) => {
      if (!object || !layer) return null;
      if (layer.id.startsWith("node:")) {
        const p = object.properties;
        return { text: `${p.label}  ${p.name ?? p.key}` };
      }
      return { text: `${layer.id.split(":")[1]}  ${object.source} -> ${object.target}` };
    },
  });
  map.addControl(overlay);

  function fit() {
    const b = model.get("bounds");
    if (!b || b.length !== 4) return;
    map.fitBounds(
      [
        [b[0], b[1]],
        [b[2], b[3]],
      ],
      { padding: 32, animate: false, maxZoom: model.get("plan") ? 22 : 17 },
    );
  }

  function draw() {
    const selection = model.get("selection") || [];
    const selected = new Set(selection.map((s) => id(s.label, s.key)));
    const trigger = selection.map((s) => id(s.label, s.key)).join("|");
    const nodes = model.get("node_layers") || [];
    const links = model.get("link_layers") || [];

    const nodeLayer = (l) => {
      const fillAlpha = l.kind === "polygon" ? 70 : 220;
      const isSelected = (f) => selected.has(id(f.properties.label, f.properties.key));
      return new deck.GeoJsonLayer({
        id: `node:${l.label}`,
        data: l.features,
        pickable: true,
        stroked: true,
        filled: true,
        pointType: "circle",
        pointRadiusUnits: "pixels",
        getPointRadius: (f) => (isSelected(f) ? 7 : 4),
        lineWidthUnits: "pixels",
        getLineWidth: (f) => (isSelected(f) ? 3 : l.kind === "point" ? 0.5 : 1.5),
        getFillColor: (f) => (isSelected(f) ? [...HIGHLIGHT, 230] : [...l.color, fillAlpha]),
        getLineColor: (f) => (isSelected(f) ? [...HIGHLIGHT, 255] : l.kind === "point" ? [255, 255, 255, 255] : [...l.color, 255]),
        updateTriggers: {
          getPointRadius: trigger,
          getLineWidth: trigger,
          getFillColor: trigger,
          getLineColor: trigger,
        },
      });
    };

    const linkLayers = (l) => {
      const touches = (d) =>
        selected.has(id(d.source_label, d.source)) || selected.has(id(d.target_label, d.target));
      // With a selection, the relationships of the selected nodes stand
      // out and the rest recede; with none, all are drawn evenly.
      const alpha = (d, full) => (selected.size === 0 ? full : touches(d) ? 255 : 18);
      const color = (d, full) => (selected.size > 0 && touches(d) ? [...HIGHLIGHT, 255] : [...l.color, alpha(d, full)]);
      const straight = l.lines.filter((d) => d.straight);
      const drawn = l.lines.filter((d) => !d.straight);
      const out = [];
      if (drawn.length > 0) {
        out.push(
          new deck.PathLayer({
            id: `link:${l.type}:paths`,
            data: drawn,
            pickable: true,
            getPath: (d) => d.path,
            getColor: (d) => color(d, 200),
            getWidth: (d) => (selected.size > 0 && touches(d) ? 4 : 2),
            widthUnits: "pixels",
            updateTriggers: { getColor: trigger, getWidth: trigger },
          }),
        );
      }
      if (straight.length > 0) {
        out.push(
          new deck.ArcLayer({
            id: `link:${l.type}:arcs`,
            data: straight,
            pickable: true,
            getSourcePosition: (d) => d.path[0],
            getTargetPosition: (d) => d.path[d.path.length - 1],
            // Faint at the start node, full at the end: direction reads
            // without an arrowhead.
            getSourceColor: (d) => color(d, 50),
            getTargetColor: (d) => color(d, 190),
            getWidth: (d) => (selected.size > 0 && touches(d) ? 3 : 1.5),
            getHeight: 0.5,
            getTilt: 45,
            updateTriggers: { getSourceColor: trigger, getTargetColor: trigger, getWidth: trigger },
          }),
        );
      }
      return out;
    };

    // Bottom to top: areas, relationships, lines, points.
    overlay.setProps({
      layers: [
        ...nodes.filter((l) => l.kind === "polygon").map(nodeLayer),
        ...links.flatMap(linkLayers),
        ...nodes.filter((l) => l.kind === "line").map(nodeLayer),
        ...nodes.filter((l) => l.kind === "point").map(nodeLayer),
      ],
    });

    legend.replaceChildren();
    for (const l of nodes) {
      legend.append(swatch(l.color), `${l.label} (${l.features.length})`);
    }
    for (const l of links) {
      legend.append(swatch(l.color), `${l.type} (${l.lines.length})`);
    }
    const note = document.createElement("span");
    note.style.marginLeft = "14px";
    note.textContent =
      selection.length === 0
        ? "click a feature to select it"
        : `${selection.length} selected (shift-click adds, a click on nothing clears)`;
    legend.append(note);
  }

  const onData = () => {
    draw();
    fit();
  };
  const onStyle = () => map.setStyle(style());
  const onHeight = () => {
    root.style.height = `${model.get("height")}px`;
    map.resize();
  };
  model.on("change:selection", draw);
  model.on("change:node_layers", onData);
  model.on("change:link_layers", onData);
  model.on("change:bounds", fit);
  model.on("change:basemap", onStyle);
  model.on("change:plan", onStyle);
  model.on("change:height", onHeight);

  draw();
  fit();
  // For tests and for poking at from the browser console.
  el.graphmap = { map, overlay };

  return () => {
    model.off("change:selection", draw);
    model.off("change:node_layers", onData);
    model.off("change:link_layers", onData);
    model.off("change:bounds", fit);
    model.off("change:basemap", onStyle);
    model.off("change:plan", onStyle);
    model.off("change:height", onHeight);
    delete el.graphmap;
    map.remove();
  };
}

export default { render };
