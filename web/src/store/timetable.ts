/** The source window belongs to the build, independently of the parts
 * currently loaded in a tab. Older packs may have no coverage record. */
export interface TimetableCoverage {
  state: "complete" | "partial" | "empty" | "interrupted";
  date: string | null;
  status: string;
  runKey: string;
  feedSha256?: string;
  cap: number | null;
  calls: number;
  trips: number;
  timedTrips: number;
  routes: number;
  timedRoutes: number;
  byRoute: Record<string, { trips: number; timedTrips: number }>;
}
const count = (n: number) => n.toLocaleString("en-US");

export function coverageText(c?: TimetableCoverage): string {
  if (!c) return "Timetable coverage unknown. Missing calls cannot rule out service.";
  const title = { complete: "All trips timed", partial: "Sampled timetable",
    interrupted: "Incomplete import", empty: "Empty service day" }[c.state];
  const cap = c.cap ? " · cap " + count(c.cap) : "";
  return title + " · " + (c.date ?? "unknown date") + cap + ". " +
    count(c.timedTrips) + "/" + count(c.trips) + " trips and " +
    count(c.timedRoutes) + "/" + count(c.routes) + " routes have timed calls. " +
    count(c.calls) + " calls." +
    (c.state === "complete" ? "" : " Missing calls or journeys cannot rule out service.");
}

export function routeNote(c: TimetableCoverage, route: string): string {
  const row = Object.hasOwn(c.byRoute, route) ? c.byRoute[route] : undefined;
  if (!row) return "Route " + route + " has no trips listed in this build.";
  if (!row.timedTrips) return "Route " + route + " has no timed calls in this build (" +
    count(row.trips) + " scheduled).";
  return "Route " + route + " has timed calls for " + count(row.timedTrips) +
    "/" + count(row.trips) + " trips.";
}

/** A notice for the Time pane, a tour or a console result. Render the
 * generic caveat even when no single route can be inferred. */
export function coverageNotice(c?: TimetableCoverage, query = ""): HTMLElement {
  const note = document.createElement("aside");
  note.className = "timetable-note";
  note.textContent = coverageText(c);
  const route = /\brouteKey\s*=\s*['"]([^'"]+)['"]/i.exec(query)?.[1];
  if (c && route) note.append(" " + routeNote(c, route));
  const link = document.createElement("a");
  link.href = "https://github.com/johnymontana/spatially-relate/blob/main/examples/tools/README.md#timetable-coverage";
  link.textContent = "Coverage and full build";
  note.append(" ", link);
  return note;
}
