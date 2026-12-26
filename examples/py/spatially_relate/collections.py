"""Offline-first OGC Features and ArcGIS readers. No HTTP client or credentials."""

from contextlib import closing
from datetime import datetime, timezone
from hashlib import sha256
import json
import re
import sqlite3
from urllib.parse import parse_qs, urlencode, urljoin, urlsplit

from pyproj import Transformer
from shapely.geometry import Polygon, box, mapping, shape
from shapely import transform
from shapely.geometry.polygon import orient

CRS84 = "http://www.opengis.net/def/crs/OGC/1.3/CRS84"
WEB = "http://www.opengis.net/def/crs/EPSG/0/3857"
CAP = 10000


class Incomplete(ValueError):
    """Never promote a collection after this exception. Keep its checkpoint."""


def require(ok, reason):
    if not ok:
        raise Incomplete(reason)


def encode(obj):
    return json.dumps(obj, allow_nan=False, sort_keys=True, separators=(",", ":"))


def fingerprint(obj):
    return sha256(encode(obj).encode()).hexdigest()


def identifier(value):
    require(
        type(value) in (str, int)
        and re.fullmatch(r"[A-Za-z0-9_-][A-Za-z0-9_.-]{0,127}", str(value)),
        "invalid stable identifier",
    )
    return str(value)


def discover(kind, metadata):
    """Normalize a selected OGC collection descriptor or an ArcGIS layer definition."""
    if kind == "ogc":
        link = next(
            (
                item
                for item in metadata["links"]
                if item.get("rel") == "items" and item.get("type") == "application/geo+json"
            ),
            None,
        )
        require(link is not None, "no GeoJSON items link")
        return {
            "layer": identifier(metadata["id"]),
            "url": link["href"],
            "crs": metadata.get("crs", [CRS84]),
            "format": link["type"],
        }
    require(
        kind == "arcgis" and "Query" in metadata["capabilities"].split(","), "query unsupported"
    )
    require(
        metadata["geometryType"]
        in ("esriGeometryPoint", "esriGeometryPolyline", "esriGeometryPolygon"),
        "unsupported layer geometry",
    )
    require(not metadata.get("hasZ") and not metadata.get("hasM"), "expected XY layer")
    fields = {f["name"]: f for f in metadata["fields"]}
    oid = metadata["objectIdField"]
    require(fields.get(oid, {}).get("type") == "esriFieldTypeOID", "missing object ID field")
    sr = metadata["extent"]["spatialReference"]
    return {
        "layer": identifier(metadata["id"]),
        "oid": oid,
        "fields": fields,
        "crs": sr.get("latestWkid", sr.get("wkid")),
        "limit": metadata["maxRecordCount"],
        "format": "esriJSON",
        "geometry": metadata["geometryType"],
    }


def rings(values):
    # Determine shells by containment, independent of provider ring orientation.
    parts = []
    for ring in values:
        require(len(ring) >= 4 and ring[0] == ring[-1], "open ring")
        p = Polygon(ring)
        require(p.is_valid and p.area > 0, "invalid ring")
        for other in parts:
            require(not other.boundary.intersects(p.boundary), "crossing or touching rings")
        parts.append(p)
    require(0 < len(parts) <= 128, "ring count")
    result = Polygon()
    for p in sorted(parts, key=lambda p: -p.area):
        result = result.symmetric_difference(p)
    return result


def esri(raw, fields):
    attrs = raw["attributes"]
    g = raw["geometry"]
    require(
        not {"z", "m", "curvePaths", "curveRings"}.intersection(g), "expected linear XY geometry"
    )
    if "rings" in g:
        require(0 < len(g["rings"]) <= 128, "ring count")
        geom = rings(g["rings"])
    elif "paths" in g:
        geom = shape({"type": "MultiLineString", "coordinates": g["paths"]})
    else:
        geom = shape({"type": "Point", "coordinates": [g["x"], g["y"]]})
    props = {}
    for name, field in fields.items():
        v = attrs[name]
        if field["type"] == "esriFieldTypeDate" and v is not None:
            require(type(v) is int, "invalid millisecond timestamp")
            v = (
                datetime.fromtimestamp(v / 1000, timezone.utc)
                .isoformat(timespec="milliseconds")
                .replace("+00:00", "Z")
            )
        domain = field.get("domain") or {}
        if domain.get("type") == "codedValue":
            legends = {v["code"]: v["name"] for v in domain["codedValues"]}
            require(v is None or v in legends, "unknown domain code")
            props[name + "Label"] = legends.get(v)
        props[name] = v
    return geom, props


def capture(
    checkpoint, spec, metadata, fetch, *, max_pages=100, max_bytes=8 * 1024 * 1024, max_features=CAP
):
    """Fetch only through the supplied callback. Return GeoJSON only after terminal proof.

    Callback returns (HTTP status, pinned revision, response bytes) with redirects disabled.
    Locations and sizes are bounded. Retry this function with the same inputs to resume.
    """
    try:
        return _capture(checkpoint, spec, metadata, fetch, max_pages, max_bytes, max_features)
    except Incomplete:
        raise
    except Exception:
        # Do not echo raw upstream messages, URLs, query credentials or record contents.
        raise Incomplete("invalid page or unavailable local checkpoint") from None


def _capture(path, spec, metadata, fetch, page_cap, byte_cap, feature_cap):
    kind = spec["kind"]
    info = discover(kind, metadata)
    provider = identifier(spec["provider"])
    revision = identifier(spec["revision"])
    api = urlsplit(spec["url"])
    require(
        api.scheme == "https"
        and api.hostname
        and not api.username
        and not api.password
        and not api.query
        and not api.fragment
        and not api.port
        and ".." not in api.path
        and re.fullmatch(r"/[A-Za-z0-9_/.-]+", api.path),
        "expected a public credential-free HTTPS endpoint",
    )
    endpoint = spec["url"]
    require(info["layer"] == identifier(spec["layer"]), "wrong collection")
    fields = spec["fields"]
    require(
        0 < len(fields) <= 32
        and len(fields) == len(set(fields))
        and all(re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]*", v) for v in fields),
        "invalid selection",
    )
    require(
        not any(
            re.search("password|credential|secret|authorization|api_?key|token", f, re.I)
            for f in fields
        ),
        "credential-like field",
    )
    require(
        not set(fields)
        & {"key", "sourceId", "sourceRevision", "provider", "geom", "loc", "srid", "bbox", "frame"},
        "reserved field",
    )
    require(
        1 <= feature_cap <= CAP and 1 <= page_cap <= 1000 and 1 <= byte_cap <= 32 * 1024 * 1024,
        "invalid cap",
    )
    lo, bot, hi, top = spec["bbox"]
    require(
        -180 <= lo < hi <= 180 and -90 <= bot < top <= 90 and hi - lo <= 180, "invalid WGS84 extent"
    )
    envelope = box(lo, bot, hi, top)
    bbox = ",".join(map(str, spec["bbox"]))
    limit = spec["limit"]
    require(type(limit) is int and 1 <= limit <= 1000, "invalid limit")
    used = 0

    def get(url):
        nonlocal used
        try:
            status, tag, body = fetch(url)
        except TimeoutError:
            raise Incomplete("timeout") from None
        except Exception:
            raise Incomplete("transport error") from None
        require(status != 429, "throttled")
        require(status == 200, "missing or refused page")
        require(tag == revision, "changed revision")
        require(isinstance(body, bytes) and len(body) <= 2 * 1024 * 1024, "page cap")
        used += len(body)
        require(used <= byte_cap, "input byte cap")
        obj = json.loads(body)
        require("error" not in obj, "service error")
        return obj

    ogc = kind == "ogc"
    if ogc:
        crs = spec["crs"]
        require(
            info["url"] == endpoint and crs in info["crs"] and crs in (CRS84, WEB),
            "collection URL or CRS mismatch",
        )
        code = 3857 if crs == WEB else 4326
        query = {
            "bbox": bbox,
            "properties": ",".join(fields),
            "limit": str(limit),
            "crs": crs,
            "f": "json",
        }
        inventory = None
    else:
        code = info["crs"]
        require(
            code in (3857, 4326) and endpoint.endswith("/" + info["layer"] + "/query"),
            "unexpected layer or SRID",
        )
        require(
            set(fields) <= info["fields"].keys() and info["oid"] not in fields,
            "unknown or repeated object ID field",
        )
        require(not any(f + "Label" in fields for f in fields), "ambiguous coded label")
        limit = min(limit, info["limit"])
        require(limit > 0, "invalid record cap")
        query = {
            "geometry": bbox,
            "geometryType": "esriGeometryEnvelope",
            "spatialRel": "esriSpatialRelIntersects",
            "inSR": "4326",
            "where": "1=1",
            "f": "json",
        }
        listing = get(endpoint + "?" + urlencode({**query, "returnIdsOnly": "true"}))
        ids = listing["objectIds"]
        require(
            not listing.get("exceededTransferLimit")
            and listing["objectIdFieldName"] == info["oid"]
            and all(type(k) is int for k in ids)
            and len(ids) == len(set(ids)),
            "incomplete ID inventory",
        )
        inventory = sorted(ids)
        require(len(inventory) <= feature_cap, "feature cap")
        query.update(
            outFields=",".join([info["oid"], *fields]), outSR=str(code), returnGeometry="true"
        )
    convert = Transformer.from_crs(code, 4326, always_xy=True).transform
    identity = fingerprint([spec, metadata, inventory])
    with closing(sqlite3.connect(path)) as db:
        db.executescript("""
          CREATE TABLE IF NOT EXISTS state(i INTEGER PRIMARY KEY, identity TEXT, data TEXT);
          CREATE TABLE IF NOT EXISTS items(k TEXT PRIMARY KEY, feature TEXT);
        """)
        stored = db.execute("SELECT identity,data FROM state WHERE i=1").fetchone()
        require(
            not stored or stored[0] == identity,
            "checkpoint belongs to another selection or revision",
        )
        state = (
            json.loads(stored[1])
            if stored
            else {
                "offset": 0,
                "size": limit,
                "total": None if ogc else len(inventory),
                "seen": [],
                "duplicates": 0,
                "splits": 0,
                "bytes": 0,
            }
        )
        require(
            state["bytes"] <= byte_cap and len(state["seen"]) <= page_cap,
            "checkpoint exceeds budget",
        )
        rows = dict(db.execute("SELECT k,feature FROM items"))
        require(len(rows) <= feature_cap, "feature cap")

        def request(offset, size):
            selection = (
                {"offset": str(offset)}
                if ogc
                else {"objectIds": ",".join(map(str, inventory[offset : offset + size]))}
            )
            return get(endpoint + "?" + urlencode({**query, **selection}))

        if stored and "last" in state:
            offset, size, expected = state["last"]
            require(fingerprint(request(offset, size)) == expected, "page drift on resume")
        if not ogc and not inventory:
            state["offset"] = None
        while state["offset"] is not None:
            offset, size = state["offset"], state["size"]
            require(offset not in state["seen"], "pagination loop")
            require(len(state["seen"]) < page_cap, "page cap")
            before = used
            obj = request(offset, size)
            if not ogc and obj.get("exceededTransferLimit"):
                require(size > 1, "exhausted transfer limit")
                state["size"] = max(1, size // 2)
                state["splits"] += 1
                continue
            page = obj["features"]
            require(isinstance(page, list) and len(page) <= limit, "record cap")
            if ogc:
                require(
                    obj["type"] == "FeatureCollection"
                    and obj.get("numberReturned", len(page)) == len(page),
                    "invalid feature count",
                )
                require(obj.get("contentCrs", CRS84) == crs, "unexpected content CRS")
                total = obj["numberMatched"]
                require(
                    type(total) is int
                    and 0 <= total <= feature_cap
                    and state["total"] in (None, total),
                    "missing, changed or capped total",
                )
                state["total"] = total
                links = [item["href"] for item in obj.get("links", []) if item["rel"] == "next"]
                require(len(links) <= 1, "ambiguous next link")
                nxt = None
                if links:
                    link = urlsplit(urljoin(endpoint, links[0]))
                    require(
                        (link.scheme, link.netloc, link.path) == (api.scheme, api.netloc, api.path)
                        and not link.fragment,
                        "unsafe next link",
                    )
                    params = parse_qs(link.query, keep_blank_values=True, strict_parsing=True)
                    start = params.pop("offset")
                    require(
                        len(start) == 1
                        and re.fullmatch("[0-9]{1,9}", start[0])
                        and all(k in query and v == [query[k]] for k, v in params.items()),
                        "changed query or unsupported cursor",
                    )
                    nxt = int(start[0])
                    require(nxt > offset and page, "pagination loop or empty continuation")
            else:
                sr = obj["spatialReference"]
                require(sr.get("latestWkid", sr.get("wkid")) == code, "changed spatial reference")
                wanted = set(inventory[offset : offset + size])
                got = {x["attributes"][info["oid"]] for x in page}
                require(
                    all(type(v) is int for v in got)
                    and wanted <= got
                    and got <= set(inventory[: offset + size]),
                    "missing or unexpected IDs",
                )
                nxt = offset + size if offset + size < len(inventory) else None
            changed = []
            for feature in page:
                if ogc:
                    source = identifier(feature["id"])
                    geom = shape(feature["geometry"])
                    props = {f: feature["properties"][f] for f in fields}
                else:
                    source = identifier(feature["attributes"][info["oid"]])
                    geom, props = esri(feature, {f: info["fields"][f] for f in fields})
                    expected = {
                        "esriGeometryPolygon": {"Polygon", "MultiPolygon"},
                        "esriGeometryPoint": {"Point"},
                        "esriGeometryPolyline": {"MultiLineString"},
                    }[info["geometry"]]
                    require(geom.geom_type in expected, "unexpected geometry type")
                require(
                    not geom.has_z and not getattr(geom, "has_m", False), "expected XY coordinates"
                )
                geom = transform(geom, convert, interleaved=False)
                require(
                    not geom.is_empty
                    and geom.is_valid
                    and box(-180, -90, 180, 90).covers(geom)
                    and envelope.intersects(geom),
                    "invalid or out-of-bounds geometry",
                )
                if geom.geom_type == "Polygon":
                    geom = orient(geom)
                elif geom.geom_type == "MultiPolygon":
                    from shapely.geometry import MultiPolygon

                    geom = MultiPolygon([orient(p) for p in geom.geoms])
                for field, value in props.items():
                    require(
                        value is None or type(value) in (int, float, str, bool),
                        "unsupported nested property",
                    )
                    if type(value) is int and abs(value) > 2**53 - 1:
                        props[field] = str(value)
                k = "/".join([provider, info["layer"], source])
                record = encode(
                    {
                        "type": "Feature",
                        "id": k,
                        "geometry": mapping(geom),
                        "properties": {
                            **props,
                            "sourceId": source,
                            "provider": provider,
                            "sourceRevision": revision,
                        },
                    }
                )
                if k in rows:
                    require(rows[k] == record, "duplicate ID with changed content")
                    state["duplicates"] += 1
                else:
                    changed.append((k, record))
                    rows[k] = record
            require(len(rows) <= state["total"], "too many distinct IDs")
            require(
                nxt is not None or len(rows) == state["total"],
                "missing terminal page or mismatched count",
            )
            state["seen"].append(offset)
            state.update(
                offset=nxt,
                last=[offset, size, fingerprint(obj)],
                bytes=state["bytes"] + used - before,
            )
            require(state["bytes"] <= byte_cap, "cumulative input cap")
            with db:
                db.executemany("INSERT INTO items VALUES (?,?)", changed)
                db.execute("INSERT OR REPLACE INTO state VALUES (1,?,?)", (identity, encode(state)))
        require(len(rows) == state["total"], "incomplete checkpoint")
        return {
            "type": "FeatureCollection",
            "features": [json.loads(rows[k]) for k in sorted(rows)],
            "audit": {
                "complete": True,
                "revision": revision,
                "distinct": len(rows),
                "pages": len(state["seen"]),
                "duplicates": state["duplicates"],
                "splits": state["splits"],
                "bytes": state["bytes"],
            },
        }
