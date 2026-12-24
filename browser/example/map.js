// Small axonometric drawing for the fixture's rectangular polygons.
// The four roofs are raised by floor count. Their colours come from Cypher.
const colors = { CX: "#7fe5cc", RX: "#ffc57b", unlinked: "#dce4e7" };
const ink = "#102f35";

function project([lon, lat]) {
  const east = (lon + 122.6775) * 700;
  const north = (lat - 45.5185) * 1000;
  return [240 + 48 * east + 66 * north, 207 + 44 * east - 32 * north];
}

function svg(parent, tag, attributes = {}) {
  const el = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [key, value] of Object.entries(attributes)) el.setAttribute(key, value);
  parent.append(el);
  return el;
}

function vertices(feature) {
  return feature.geometry.coordinates[0].slice(0, -1).map(project);
}

function center(points) {
  return [0, 1].map((i) => points.reduce((sum, p) => sum + p[i], 0) / points.length);
}

export function drawMap(map, zones, blocks, links) {
  map.replaceChildren();
  for (const zone of zones.features) {
    const code = zone.properties.zone;
    const points = vertices(zone);
    svg(map, "polygon", {
      points: points.join(" "), fill: colors[code], "fill-opacity": .1,
      stroke: colors[code], "stroke-width": 2, "stroke-dasharray": "6 5",
    });
    const [x, y] = points.reduce((a, b) => a[1] < b[1] ? a : b);
    svg(map, "text", { x, y: y - 16, fill: colors[code] }).textContent = code;
  }

  const buildings = blocks.features.map((block) => ({ block, base: vertices(block) }));
  buildings.sort((a, b) => center(a.base)[1] - center(b.base)[1]);
  for (const { block, base } of buildings) {
    const { name, floors } = block.properties;
    const zone = links.find((row) => row.id === block.id)?.zone;
    const fill = colors[zone ?? "unlinked"];
    const roof = base.map(([x, y]) => [x, y - floors * 2.7]);
    const group = svg(map, "g");
    svg(group, "title").textContent = `${name} · ${floors} floors · ${zone ?? "unlinked"}`;
    // Exterior rings are counter-clockwise before projection. Only draw
    // the sides facing the viewer, with the eastern wall in shadow.
    for (let i = 0; i < base.length; i++) {
      const j = (i + 1) % base.length;
      if (base[j][0] <= base[i][0]) continue;
      const points = [base[i], base[j], roof[j], roof[i]].join(" ");
      svg(group, "polygon", { points, fill });
      svg(group, "polygon", {
        points, fill: ink, "fill-opacity": base[j][1] < base[i][1] ? .52 : .23, stroke: ink,
      });
    }
    svg(group, "polygon", { points: roof.join(" "), fill, stroke: ink });
    const [x, y] = center(roof);
    svg(group, "text", { x, y, fill: ink }).textContent = block.id;
  }
}
