/** Pure text for console output or a browser status region. Keep raw IDs local. */
export function serviceReport(result) {
  const { service, legs } = result;
  const { freshness } = service;
  const source = freshness.source ?? "no snapshot";
  const explanation = freshness.basis === "scheduled"
    ? "Scheduled (" + freshness.reason + ")"
    : "Schedule with updates";
  const age = freshness.ageS === null ? "" : ", snapshot age " + freshness.ageS + " s";
  return [
    service.serviceDate + " " + service.timezone + " · " + service.agency + " " + service.revision +
      " · " + service.coverage + " coverage",
    explanation + " · " + source + age,
    ...freshness.applied.map(change => change.tripKey + " " + change.action + ", age " + change.ageS + " s"),
    result.ok ? result.seconds + " s · " + result.transfers + " transfers · " + result.status + " access" : result.reason,
    ...(legs ?? []).map(l => [l.depart, l.arrive, l.kind, l.tripKey, l.from, "→", l.to].filter(Boolean).join(" "))
  ].join("\n");
}
