"""Bounded GPX and local fixes. Keep source evidence apart from derived decisions."""

from collections import Counter
from datetime import datetime
from hashlib import sha256
import math
import re

from defusedxml import ElementTree


def check(ok, why):
    if not ok:
        raise ValueError(why)


def identifier(value):
    check(
        isinstance(value, str) and re.fullmatch(r"[A-Za-z0-9_-]{1,64}", value), "invalid opaque ID"
    )
    return value


def timestamp(value):
    try:
        check(isinstance(value, str) and len(value) <= 64, "invalid time")
        time = datetime.fromisoformat(value.replace("Z", "+00:00"))
        check(time.tzinfo is not None, "naive time")
        return time.timestamp()
    except (ValueError, AttributeError, OverflowError):
        raise ValueError("expected timestamp with timezone") from None


def gpx(raw, *, device, received, revision):
    """Normalize GPX 1.1, retaining segment boundaries and any missing times."""
    check(isinstance(raw, bytes) and len(raw) <= 1024 * 1024, "GPX over 1 MiB")
    identifier(device)
    identifier(revision)
    timestamp(received)
    try:
        root = ElementTree.fromstring(raw, forbid_dtd=True)
    except Exception:
        raise ValueError("invalid GPX") from None
    ns = "{http://www.topografix.com/GPX/1/1}"
    check(root.tag == ns + "gpx" and root.get("version") == "1.1", "expected GPX 1.1")
    output = []
    fingerprint = sha256(raw).hexdigest()[:32]
    for segment, seg in enumerate(root.iter(ns + "trkseg")):
        for pos, point in enumerate(seg.findall(ns + "trkpt")):
            check(len(output) < 2048, "too many GPX points")
            try:
                x, y = float(point.attrib["lon"]), float(point.attrib["lat"])
            except (KeyError, ValueError):
                raise ValueError("invalid GPX location") from None
            output.append(
                {
                    "device": device,
                    "event": f"{fingerprint}-{segment}-{pos}",
                    "sensor": point.findtext(ns + "time"),
                    "received": received,
                    "clock": "gpx",
                    "xy": [x, y],
                    "frame": "WGS84",
                    "transform": revision,
                    "level": None,
                    "accuracy": None,
                    "bearing": None,
                    "segment": str(segment),
                }
            )
    check(output, "missing track")
    return output


def finite(x):
    return type(x) in (int, float) and math.isfinite(x)


def distance(a, b):
    x, y = a["xy"]
    u, v = b["xy"]
    if a["frame"] != "WGS84":
        return math.hypot(x - u, y - v)
    t = (
        math.sin(math.radians(y - v) / 2) ** 2
        + math.cos(math.radians(y))
        * math.cos(math.radians(v))
        * math.sin(math.radians(x - u) / 2) ** 2
    )
    return 12742000 * math.asin(math.sqrt(min(1, t)))


def replay(
    events, *, now, retain_s=86400, max_age_s=60, max_gap_s=30, speed_mps=60, max_accuracy_m=15
):
    """Rebuild from one complete local window. No snapping or automatic asset assignment."""
    current = timestamp(now)
    check(
        all(
            finite(v) and v > 0 for v in [retain_s, max_age_s, max_gap_s, speed_mps, max_accuracy_m]
        ),
        "invalid limits",
    )
    check(0 < len(events) <= 2048, "expected up to 2048 events")
    rows = {}
    fields = {
        "device",
        "event",
        "sensor",
        "received",
        "clock",
        "xy",
        "frame",
        "transform",
        "level",
        "accuracy",
        "bearing",
        "segment",
    }
    dropped = 0
    for e in events:
        check(
            all(
                v is None or isinstance(v, str) and len(v) <= 64
                for v in (e.get("sensor"), e.get("received"))
            ),
            "invalid time",
        )
        check(set(e) == fields, "unexpected schema")
        for key in ("event", "device", "frame", "segment"):
            identifier(e[key])
        for key in ("clock", "transform", "level"):
            if e[key] is not None:
                identifier(e[key])
        check(
            isinstance(e["xy"], list) and len(e["xy"]) == 2 and all(finite(v) for v in e["xy"]),
            "invalid fix",
        )
        x, y = e["xy"]
        check(e["frame"] != "WGS84" or (-180 <= x <= 180 and -90 <= y <= 90), "invalid lon/lat")
        acc, heading = e["accuracy"], e["bearing"]
        check(acc is None or finite(acc) and acc >= 0, "invalid accuracy")
        check(heading is None or finite(heading) and 0 <= heading < 360, "invalid bearing")
        key = (e["device"], e["event"])
        received = timestamp(e["received"])
        sensor = timestamp(e["sensor"]) if e["sensor"] is not None else None
        if key in rows:
            prior = rows[key][2]
            check(all(prior[k] == e[k] for k in fields - {"received"}), "conflicting event ID")
            if (received, e["received"]) >= (rows[key][1], prior["received"]):
                continue
        rows[key] = sensor, received, {**e, "xy": e["xy"].copy()}
    evidence = []
    for sensor, received, e in rows.values():
        if current - received > retain_s:
            dropped += 1
        else:
            evidence.append((sensor, received, e))

    def order(row):
        sensor, _, e = row
        return e["device"], sensor if sensor is not None else math.inf, e["event"]

    evidence.sort(key=order)
    decisions = []
    last = {}
    for sensor, received, e in evidence:
        flags = []
        if not e["clock"] or sensor is None:
            flags.append("missing-time")
        if not e["transform"]:
            flags.append("missing-transform")
        if e["frame"] != "WGS84" and e["level"] is None:
            flags.append("unknown-level")
        if e["accuracy"] is None or e["accuracy"] > max_accuracy_m:
            flags.append("uncertain-position")
        if received > current or sensor is not None and sensor > received:
            flags.append("clock")
        if sensor is not None and current - sensor > max_age_s:
            flags.append("stale")
        if e["device"] in last:
            other, time, arrival = last[e["device"]]
            if received < arrival:
                flags.append("reordered-receipt")
            if e["frame"] != other["frame"]:
                flags.append("frame-change")
            if e["segment"] != other["segment"]:
                flags.append("segment-break")
            if e["level"] != other["level"]:
                flags.append("level-change")
            if e["transform"] != other["transform"]:
                flags.append("transform-change")
            if sensor is not None and time is not None:
                if sensor - time > max_gap_s:
                    flags.append("gap")
                if not {
                    "frame-change",
                    "segment-break",
                    "level-change",
                    "transform-change",
                }.intersection(flags):
                    allowance = (e["accuracy"] or 0) + (other["accuracy"] or 0)
                    if distance(e, other) > allowance + speed_mps * (sensor - time):
                        flags.append("speed")
        last[e["device"]] = (e, sensor, received)
        decisions.append(
            {
                "device": e["device"],
                "event": e["event"],
                "flags": flags,
                "status": "review" if flags else "candidate",
            }
        )
    return {"sources": [e for _, _, e in evidence], "decisions": decisions, "expired": dropped}


def summary(report):
    counts = Counter(reason for d in report["decisions"] for reason in d["flags"])
    return {
        "profile": "counts-only-v1",
        "retained": len(report["sources"]),
        "expired": report["expired"],
        "reasons": dict(sorted(counts.items())),
        "omitted": ["source IDs", "coordinates", "floor", "time", "bearing", "transform"],
    }
