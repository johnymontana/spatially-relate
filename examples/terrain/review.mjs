// Convert reviewed encounters to application facts. The graph owns key
// generation and revision checks. This example never alters SEGMENT edges.
export function crossingFacts(store, encounters, assertionsAt) {
  return encounters.filter(r => r.kind === "crossing").map(row => {
    const assessment = store.assessCrossing({
      pair: [row.route, row.target], occurrence: row.occurrence,
      atM: row.startM, lengthM: row.lengthM, toleranceM: 0.1,
      assertions: assertionsAt(row),
    });
    return {
      from: row.route, to: row.target, predicate: "CROSSES_WATER",
      occurrence: JSON.stringify([row.part, row.occurrence]),
      evidence: { row, assessment },
    };
  });
}

// Only call with accepted windows from a completed observation campaign.
// Uncertain sightings stay available in the review report.
export function sightFacts(route, report) {
  if (report.offset !== 0 || !report.complete || !report.completeObstacles) throw new Error("Incomplete sight-line model");
  return report.windows.filter(w => w.state === "visible").map(window => ({
    from: route, to: window.target, predicate: "VISIBLE_FROM_ROUTE",
    occurrence: String(window.occurrence),
    evidence: { window, terrain: report.band, resolutionM: report.resolutionM },
  }));
}

// Map one whole directed SEGMENT onto the travelled route. If the route
// clips the segment, clip these intervals to the same subrange first.
// The importer has already oriented each "local" interval for this arc.
export function segmentAssertions(segment, { source, subject, startM, endM }) {
  const out = [];
  function add(method, fields, [a,b] = [0,1]) {
    out.push({ source, subject, method,
      id: JSON.stringify([source, segment.key, startM, method, out.length]),
      startM: startM + a * (endM - startM),
      endM: startM + b * (endM - startM), ...fields });
  }
  if (segment.roadIntervals) {
    const { version, fields } = JSON.parse(segment.roadIntervals);
    if (version !== 1) throw new Error("Unknown road interval version");
    for (const field of ["roadFlags", "level"]) {
      for (const { local, rule, applies } of fields[field] ?? []) {
        // Leave seasonal and other conditional observations for review.
        if (!local || applies !== true || Object.keys(rule.when ?? {}).some(k => k !== "heading")) continue;
        if (field === "level" && Number.isInteger(rule.value)) {
          add("level_rules", { level: { system: "overture:" + source, value: rule.value } }, local);
        }
        if (field === "roadFlags" && Array.isArray(rule.values)) {
          if (rule.values.includes("is_bridge")) add("road_flags", { structure: "bridge" }, local);
          if (rule.values.includes("is_tunnel")) add("road_flags", { structure: "tunnel" }, local);
        }
      }
    }
  }
  if (Number.isInteger(segment.osmLayer)) {
    add("layer", { level: { system: "osm:" + source, value: segment.osmLayer } });
  }
  if (segment.osm_bridge === "yes") add("bridge", { structure: "bridge" });
  if (segment.osm_tunnel === "yes") add("tunnel", { structure: "tunnel" });
  if (segment.osm_tunnel === "culvert") add("tunnel", { structure: "culvert" });
  if (segment.osm_ford === "yes") add("ford", { structure: "ford" });
  return out;
}
