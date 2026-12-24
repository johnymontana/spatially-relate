import type { NodeWithClientPosition } from "@neo4j-nvl/base";
import { parseWkt } from "../geo";
import { portland, type LocatedNode } from "./result";
import streets from "./portland.json";
import floorplan from "../../../fixtures/warehouse/rooms.geojson?raw";

const svg = "http://www.w3.org/2000/svg";
type Project = (x: number, y: number) => [number, number];

function path(points: number[][], project: Project) {
  return points.map(([x, y], i) => (i ? "L" : "M") + project(x, y).join(",")).join("");
}

// One SVG group follows NVL's viewport. The basemap is independent of
// the query, whereas the colored footprints belong to the returned nodes.
export function backdrop(layer: SVGSVGElement, frame: string, nodes: LocatedNode[]) {
  const group = document.createElementNS(svg, "g");
  layer.replaceChildren(group);
  const features = document.createElementNS(svg, "g");
  function line(d: string, kind: string) {
    const el = document.createElementNS(svg, "path");
    el.setAttribute("d", d);
    el.setAttribute("class", kind);
    (kind.startsWith("road") ? group : features).append(el);
    return el;
  }
  function label(text: string, x: number, y: number, angle: number) {
    const el = document.createElementNS(svg, "text");
    el.setAttribute("transform", `translate(${x},${y}) rotate(${angle})`);
    el.textContent = text;
    group.append(el);
  }
  if (frame === "WGS 84") {
    const roads = streets.streets.map(points => path(points, portland)).join("");
    line(roads, "road-border");
    line(roads, "road");
    for (const { name, at, angle } of streets.labels) {
      label(name, ...portland(at[0], at[1]), angle);
    }
    for (const n of nodes) {
      const geom = parseWkt(String(n.props.geom));
      if (geom?.type !== "Polygon") continue;
      const area = line(geom.coordinates.map(ring => path(ring, portland) + "Z").join(""), "polygon");
      area.setAttribute("stroke", n.color!);
      area.setAttribute("fill", n.color!);
    }
  } else if (frame === "Warehouse") {
    for (const room of JSON.parse(floorplan).features) {
      const ring = room.geometry.coordinates[0];
      line(path(ring, (x, y) => [10 * x, -10 * y]) + "Z", "room");
      label(room.properties.name, (ring[0][0] + ring[1][0]) * 5, -10 * ring[0][1] - 18, 0);
    }
  }

  group.append(features);
  const bounds = features.childElementCount ? features.getBBox() : undefined;
  function render(scale: number, x: number, y: number) {
    group.setAttribute("transform",
      `translate(${layer.clientWidth / 2},${layer.clientHeight / 2}) scale(${scale}) translate(${-x},${-y})`);
    group.style.fontSize = (11 / scale) + "px";
    group.classList.toggle("zoomed-out", scale < 0.36);
  }
  return { render, bounds };
}

// NVL's in-node text becomes tiny on a fitted map. Place names in CSS
// pixels beside the circles and omit collisions at the current zoom.
export function captions(svgLayer: SVGSVGElement, nodes: LocatedNode[]) {
  svgLayer.replaceChildren();
  const labels = new Map(nodes.slice(0, 40).map(n => {
    const label = document.createElementNS(svg, "text");
    label.textContent = n.caption.slice(0, 32);
    svgLayer.append(label);
    return [n.id, { label, width: label.getComputedTextLength() / 2 + 3 }] as const;
  }));
  return (rendered: NodeWithClientPosition[], scale: number) => {
    const width = svgLayer.clientWidth, height = svgLayer.clientHeight;
    const circles = rendered.map(({ size, clientPosition }) => ({
      ...clientPosition, radius: (size ?? 13) * scale * window.devicePixelRatio,
    }));
    const occupied = circles.map(({ x, y, radius }) => ({ x, y, w: radius, h: radius }));
    rendered.forEach(({ id }, i) => {
      const item = labels.get(id);
      if (!item) return;
      const { label, width: w } = item;
      const { x, y, radius } = circles[i];
      const dx = (radius + w + 4) * (x < width / 2 ? -1 : 1);
      const dy = radius + 13;
      const spot = [[x + dx, y], [x - dx, y], [x, y - dy], [x, y + dy]].find(([cx, cy]) =>
        cx >= w && cx + w < width && cy > 10 && cy + 10 < height &&
        !occupied.some(b => Math.abs(cx - b.x) < w + b.w && Math.abs(cy - b.y) < 9 + b.h)
      );
      label.style.display = spot ? "" : "none";
      if (spot) {
        label.setAttribute("x", String(spot[0]));
        label.setAttribute("y", String(spot[1]));
        occupied.push({ x: spot[0], y: spot[1], w, h: 9 });
      }
    });
  };
}
