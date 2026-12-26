"""Measure the timed subset of one GTFS service day, independently of playback."""

import json
from collections import Counter
from datetime import datetime


def coverage(trips, calls, runs):
    """Summarise store rows. Call keys include the sequence, even on a loop."""
    runs = [r for r in runs if r.get("tool") == "gtfs-to-graph"]
    if not runs:
        return None  # e.g. the robot timetable has no GTFS service day
    run = max(runs, key=lambda r: (r.get("startedAtMs", 0), r["key"]))
    # Failed runs can contain the original invalid date in their arguments.
    try:
        args = json.loads(run.get("args") or "{}")
        raw_date = args.get("date")
        date = datetime.strptime(str(raw_date).replace("-", ""), "%Y%m%d").date().isoformat() if raw_date else None
    except (AttributeError, TypeError, ValueError):
        args, date = {}, None
    scheduled = {t["key"]: t["routeKey"] for t in trips}
    routes = Counter(scheduled.values())
    timed = set()
    count = 0
    inconsistent = date is None
    for call in calls:
        count += 1
        if call["tripKey"] not in scheduled or scheduled[call["tripKey"]] != call["routeKey"]:
            inconsistent = True
        else:
            timed.add(call["tripKey"])
    by_route = Counter(scheduled[t] for t in timed)
    status = run.get("status", "unknown")
    if status not in ("complete", "window") or inconsistent or run.get("skipped", 0):
        state = "interrupted"
    elif not scheduled:
        state = "empty"
    elif status == "window" or len(timed) != len(scheduled):
        state = "partial"
    else:
        state = "complete"
    return {
        "state": state, "date": date, "status": status, "runKey": run["key"],
        "cap": args.get("max-trips"), "calls": count,
        "trips": len(scheduled), "timedTrips": len(timed),
        "routes": len(routes), "timedRoutes": len(by_route),
        "byRoute": {k: {"trips": routes[k], "timedTrips": by_route[k]} for k in sorted(routes)},
    }


def read_coverage(conn):
    """Recompute the same coverage as the pack builder from a read-only store."""
    def rows(statement):
        after = -1
        while True:
            page = conn.execute(
                statement + " ORDER BY id(n) LIMIT 4096", {"after": after}
            ).fetchall()
            yield from page
            if len(page) < 4096:
                return
            after = page[-1]["id"]

    return coverage(
        rows("MATCH (n:Trip) WHERE id(n) > $after RETURN id(n) AS id, n.key AS key, n.routeKey AS routeKey"),
        rows("MATCH (n:StopTime) WHERE id(n) > $after RETURN id(n) AS id, n.tripKey AS tripKey, n.routeKey AS routeKey"),
        rows("MATCH (n:GeoImportRun) WHERE id(n) > $after RETURN id(n) AS id, n.key AS key, "
             "n.startedAtMs AS startedAtMs, n.tool AS tool, n.skipped AS skipped, n.status AS status, n.args AS args"),
    )


def describe(c):
    """Plain-language caption for a notebook, using the actual input revision."""
    if c is None:
        return "No GTFS run recorded. Timetable coverage is unknown."
    cap = "unlimited" if c["cap"] == 0 else f'{c["cap"]:,}' if c["cap"] else "unknown"
    text = (
        f'{c["date"] or "Unknown date"} · {c["state"].capitalize()} timetable · '
        f'{c["timedTrips"]:,}/{c["trips"]:,} trips and {c["timedRoutes"]:,}/{c["routes"]:,} '
        f'route keys have timed calls. {c["calls"]:,} calls. Trip cap {cap}.'
    )
    if c["state"] != "complete":
        text += " An absent trip or itinerary does not establish that no service ran."
    return text
