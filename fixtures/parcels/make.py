"""Writes the synthetic parcel fixtures. Every parcel, name, address and code is invented.

    python3 fixtures/parcels/make.py [--out DIR]

The output is a function of this file alone: a fixed seed, no clock, no network. Re-running
it with the same library versions rewrites the same bytes.
"""

from __future__ import annotations

import argparse
import csv
import datetime
import hashlib
import itertools
import json
import random
import shutil
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1]))

import numpy as np
import pyarrow as pa
import pyarrow.parquet as pq
import pyogrio
import shapely

from parcels import schema
from parcels.schema import release as contract

SEED = 20270101
CELL = 0.001
ROW_GROUP = 10
RETRIEVED = datetime.date(2027, 1, 15)
LICENSE_URL = "https://example.org/licence"


def box(x0: float, y0: float, i: int, j: int, w: int = 1):
    """`w` lattice cells, starting at column i and row j, from the origin (x0, y0)."""
    return shapely.box(x0 + i * CELL, y0 + j * CELL, x0 + (i + w) * CELL, y0 + (j + 1) * CELL)


# --- normalised files --------------------------------------------------------------------

OWNERS = [
    ("Alder Row Holdings LLC", "company"),
    ("Town of Example", "government"),
    ("Jordan Example", "individual"),
    ("ALDER ROW HOLDINGS, L.L.C.", "company"),  # the same owner key as the first
    ("The Sample Family Trust", "individual"),
    ("Placeholder Bakery Inc", "company"),
    ("Estate of Casey Example", "individual"),
    (None, "unknown"),
    ("Morgan Sample", "individual"),
    ("Jordan Example & Alder Row Holdings LLC", "individual"),  # a person among the names
]
USES = [
    ("1", "Residential", "residential"),
    ("2", "Commercial", "commercial"),
    ("3", "Manufacturing", "industrial"),
    ("4", "Agricultural", "agricultural"),
    ("V", "Vacant land", "vacant"),
    ("X", "Exempt", "public"),
    ("M", "Mixed use", "mixed"),
    ("U", "Utility", "other"),
    ("?", None, "unknown"),
]


def us_row(rng: random.Random, n: int, jurisdiction: str, i: int, j: int) -> dict:
    """The attributes of the n-th US parcel, in lattice cell (i, j)."""
    use_code, use_desc, use_class = USES[n % len(USES)]
    owner, owner_kind = OWNERS[n % len(OWNERS)]
    land = 1000.0 * rng.randint(20, 90)
    vacant = use_class == "vacant"
    improvement = 0.0 if vacant else 1000.0 * rng.randint(80, 400)
    number, street = str(100 + 2 * n), ("Alder Row", "Placeholder St", "Sample Ave")[j % 3]
    unit = f"Unit {n % 4 + 1}" if n % 7 == 3 else None
    block_group = f"{jurisdiction}000100{1 + j // 3}"
    row = {
        "roll_year": 2026,
        "address": " ".join(p for p in (number, street, unit) if p),
        "number": number,
        "street": street,
        "unit": unit,
        "locality": "Exampleton",
        "postcode": "99990",
        "use_code": use_code,
        "use_desc": use_desc,
        "use_class": use_class,
        "land_value": land,
        "improvement_value": improvement,
        "total_value": land + improvement,
        "value_year": 2026,
        "currency": "USD",
        "tax_amount": round((land + improvement) * 0.0175, 2),
        "tax_year": 2026,
        "year_built": None if vacant else rng.randint(1890, 2024),
        "building_area_m2": None if vacant else float(rng.randint(80, 900)),
        "building_count": 0 if vacant else 1,
        "units": None if vacant else rng.randint(1, 4),
        "bedrooms": rng.randint(1, 5) if use_class == "residential" else None,
        "lot_area_m2": float(rng.randint(8900, 9100)),
        "owner_kind": owner_kind,
        "owner_name": owner,
        "owner_name_2": "Riley Example" if owner == "Jordan Example" else None,
        "owner_mailing": f"PO Box {n}, Exampleton" if owner else None,
        "area_state": jurisdiction[:2],
        "area_county": jurisdiction,
        "area_place": "9900100" if i < 4 else None,
        "area_zcta": "99990" if i < 3 else "99991",
        "area_tract": block_group[:11],
        "area_block_group": block_group,
        "area_block": f"{block_group}00{i // 2}",
        "raw": json.dumps({"ZONING": f"R-{n % 3 + 1}"}, separators=(",", ":")),
    }
    if n % 3 == 0:
        date = datetime.date(2015, 1, 1) + datetime.timedelta(days=rng.randint(0, 4000))
        row |= {"last_sale_date": date, "last_sale_price": 1000.0 * rng.randint(90, 500)}
        row |= {"last_sale_year": date.year, "last_sale_month": date.month}
    return row


SALE = ("last_sale_date", "last_sale_year", "last_sale_month", "last_sale_price")
ADDRESS = ("address", "number", "street", "unit", "locality", "postcode")
VALUE_AND_TAX = (
    *("land_value", "improvement_value", "total_value", "value_kind", "value_year"),
    *("market_value", "currency", "tax_amount", "tax_year"),
)


def county_99001() -> list[tuple]:
    """Lattice 6 by 5: a stack of three in one cell, a parcel of two parts, a repeated
    parcel number, and one simple parcel in every other cell."""
    rng = random.Random(SEED)
    x0, y0 = -87.5, 43.2
    out = []
    cells = [(i, j) for j in range(5) for i in range(6)]
    for i, j in cells:
        if (i, j) == (5, 4):
            continue  # the second part of the parcel at (3, 4)
        shape = box(x0, y0, i, j)
        ids = [f"0{j}{i}-100"]
        if (i, j) == (2, 2):
            ids = [f"022-10{u}" for u in (1, 2, 3)]
        elif (i, j) == (3, 4):
            shape = shapely.MultiPolygon([shape, box(x0, y0, 5, 4)])
        elif (i, j) == (1, 3):
            ids = ["030-100"]  # also the number of the parcel at (0, 3)
        for parcel_id in ids:
            n = len(out)
            row = us_row(rng, n, "99001", i, j) | {"parcel_id": parcel_id}
            row |= {"value_kind": "assessed", "market_value": round(row["total_value"] * 1.25, 2)}
            if (i, j) == (0, 0):
                row |= dict.fromkeys(ADDRESS)
            if (i, j) == (4, 0):
                row |= dict.fromkeys(VALUE_AND_TAX)
                row |= dict.fromkeys(SALE)
            out.append((row, shape))
    return out


def county_99003() -> list[tuple]:
    """Lattice 4 by 3, whose west side is the east side of 99001."""
    rng = random.Random(SEED + 1)
    x0, y0 = -87.494, 43.2
    out = []
    for n, (j, i) in enumerate(itertools.product(range(3), range(4))):
        # A slash in the number: a key is split at its first two slashes only.
        row = us_row(rng, n, "99003", i, j) | {"parcel_id": f"{j + 1}/{i + 1:03}"}
        # This source gives the year and month of a sale, and once only the year.
        row["last_sale_date"] = None
        if n == 0:
            row["last_sale_month"] = None
        out.append((row | {"value_kind": "market", "tax_amount": None, "tax_year": None},
                    box(x0, y0, i, j)))  # fmt: skip
    return out


def canada() -> list[tuple]:
    """Four polygons, then two assessed units that the source publishes as points."""
    rng = random.Random(SEED + 2)
    x0, y0 = -61.5, 48.0
    out = []
    for n in range(6):
        i, j = n % 3, n // 3
        land, building = 1000.0 * rng.randint(20, 90), 1000.0 * rng.randint(80, 400)
        shape = box(x0, y0, i, j)
        row = {
            "parcel_id": f"9901-{n:04}",
            "roll_year": 2026,
            "address": f"{10 + n} rue de l'Exemple",
            "number": str(10 + n),
            "street": "rue de l'Exemple",
            "locality": "Exempleville",
            "use_code": "1000",
            "use_desc": "Logement",
            "use_class": "residential",
            "land_value": land,
            "improvement_value": building,
            "total_value": land + building,
            "value_kind": "assessed",
            "value_year": 2025,
            "currency": "CAD",
            "year_built": rng.randint(1900, 2020),
            "units": rng.randint(1, 6),
            "area_province": "99",
            "area_cd": "9901",
            "area_csd": "9901001",
            "area_ct": "9990001.00",
            "area_da": "99010001",
            "area_db": f"9901000100{1 + j}",
            "area_fsa": "X9X",
        }
        out.append((row, shape if n < 4 else shape.centroid))
    return out


def britain() -> list[tuple]:
    """Title extents: an identifier, a polygon and nothing else from the source."""
    x0, y0 = -4.7, 53.9
    out = []
    for n in range(6):
        i, j = n % 3, n // 3
        row = {
            "parcel_id": str(99000001 + n),
            "area_country": "E92000001",
            "area_region": "E12999001",
            "area_lad": "E09999001",
            "area_ward": "E05999001",
            "area_msoa": "E02999001",
            "area_lsoa": "E01999001",
            "area_oa": f"E0099900{1 + j}",
            "area_postcode_district": "ZZ99" if n else None,
        }
        out.append((row, box(x0, y0, i, j)))
    return out


def finish(country: str, region: str, jurisdiction: str, source: str, parcels) -> list[dict]:
    """What the pipeline derives: keys, boxes and stacks. The rows come back in file order."""
    rows = []
    for attributes, geom in parcels:
        geom = schema.canonical_geometry(geom)
        x0, y0, x1, y1 = geom.bounds
        rows.append(
            attributes
            | {
                "country": country,
                "region": region,
                "jurisdiction": jurisdiction,
                "source_id": source,
                "retrieved": RETRIEVED,
                "geometry": shapely.to_wkb(geom, byte_order=1),
                "bbox": {"xmin": x0, "ymin": y0, "xmax": x1, "ymax": y1},
                "_geom": geom,
            }
        )
    # Repeated numbers: the largest area first, then the smallest WKB.
    rows.sort(key=lambda r: (r["parcel_id"].encode(), -r["_geom"].area, r["geometry"]))
    for _, same in itertools.groupby(rows, key=lambda r: r["parcel_id"]):
        for repeat, row in enumerate(same, 1):
            row["key"] = schema.make_key(country, jurisdiction, row["parcel_id"], repeat)
            row["id"] = row["key"]
    stacks: dict[str, list[dict]] = {}
    for row in rows:
        stacks.setdefault(schema.stack_id(country, jurisdiction, row["_geom"]), []).append(row)
    for stack, members in stacks.items():
        lead = min(r["key"].encode() for r in members)
        for row in members:
            row["stack_id"] = stack if len(members) > 1 else None
            row["stack_size"] = len(members)
            row["stack_lead"] = row["key"].encode() == lead
    extent = shapely.total_bounds([r["_geom"] for r in rows])
    rows.sort(key=lambda r: (hilbert(r["bbox"], extent), r["key"].encode()))
    return rows


def hilbert(bbox: dict, extent, order: int = 16) -> int:
    """Position of the box's centre along a Hilbert curve over `extent`."""
    side = 1 << order
    x0, y0, x1, y1 = extent
    x = min(side - 1, int(((bbox["xmin"] + bbox["xmax"]) / 2 - x0) / (x1 - x0) * side))
    y = min(side - 1, int(((bbox["ymin"] + bbox["ymax"]) / 2 - y0) / (y1 - y0) * side))
    d, s = 0, side >> 1
    while s:
        rx, ry = int(bool(x & s)), int(bool(y & s))
        d += s * s * ((3 * rx) ^ ry)
        if not ry:
            if rx:
                x, y = side - 1 - x, side - 1 - y
            x, y = y, x
        s >>= 1
    return d


def public(row: dict) -> dict:
    """The public form of a row: the only owner names left are recognised organisations."""
    keep = {c["name"] for c in schema.columns("public")}
    row = {k: v for k, v in row.items() if k in keep}
    name = row.get("owner_name")
    if name and not schema.may_publish_owner(name, row["owner_kind"]):
        row["owner_name"] = None
    return row


def write(root: Path, rows: list[dict], profile: str, *sources: dict, part: int = 0) -> None:
    first = rows[0]
    path = (
        root
        / f"country={first['country']}"
        / f"region={first['region']}"
        / f"jurisdiction={first['jurisdiction']}"
        / f"part-{part}.parquet"
    )
    path.parent.mkdir(parents=True, exist_ok=True)
    fields = schema.arrow_schema(profile)
    geoms = [r["_geom"] for r in rows]
    corners = ("xmin", "ymin", "xmax", "ymax")
    geo = {
        "version": "1.1.0",
        "primary_column": "geometry",
        "columns": {
            "geometry": {
                "encoding": "WKB",
                "geometry_types": sorted({g.geom_type for g in geoms}),
                "orientation": "counterclockwise",
                "bbox": [float(v) for v in shapely.total_bounds(geoms)],
                "covering": {"bbox": {c: ["bbox", c] for c in corners}},
            }
        },
    }
    if profile == "public":
        rows = [public(r) for r in rows]
    table = pa.Table.from_pylist(
        [{n: r.get(n) for n in fields.names} for r in rows], schema=fields
    ).replace_schema_metadata(
        {
            "geo": json.dumps(geo),
            "parcels:schema": schema.version(),
            "parcels:profile": profile,
            "parcels:sources": json.dumps(list(sources)),
        }
    )
    pq.write_table(table, path, compression="zstd", row_group_size=ROW_GROUP)


def source_entry(id: str, license_class: str, roll_year: int | None) -> dict:
    return {
        "id": id,
        "license_class": license_class,
        "license_url": LICENSE_URL,
        "attribution": "Synthetic data, Example Land Office" if license_class != "open" else None,
        "retrieved": RETRIEVED.isoformat(),
        "roll_year": roll_year,
    }


def normalised(out: Path) -> dict:
    """Writes normalised/ and full/ and returns the counts an importer should reach."""
    files = [
        ("us", "zz", "99001", "us-zz-example", "open", 2026, county_99001()),
        ("us", "zz", "99003", "us-zz-sample", "attribution", 2026, county_99003()),
        ("ca", "zz", "9901001", "ca-zz-exemple", "attribution", 2026, canada()),
        ("gb", "eng", "E09999001", "gb-eng-example", "attribution", None, britain()),
    ]
    counts = {}
    done = {}
    for country, region, jurisdiction, source, license_class, roll_year, parcels in files:
        rows = finish(country, region, jurisdiction, source, parcels)
        done[jurisdiction] = rows
        entry = source_entry(source, license_class, roll_year)
        write(out / "normalised", rows, "public", entry)
        counts[f"normalised/{country}/{jurisdiction}"] = count([public(r) for r in rows], rows)
        if jurisdiction == "99001":
            write(out / "full", rows, "full", entry)
            counts[f"full/{country}/{jurisdiction}"] = count(rows, rows)
    both = done["99001"] + done["99003"]
    counts["normalised/us"] = count([public(r) for r in both], both)
    return counts


def count(rows: list[dict], shapes: list[dict]) -> dict:
    """The nodes and links of an import with --owners, --history and --sales."""
    owners, owned = set(), 0
    for r in rows:
        keys = {
            schema.owner_key(r["jurisdiction"], r[c])
            for c in ("owner_name", "owner_name_2")
            if r.get(c)
        } - {None}
        owners |= keys
        owned += len(keys)
    leads = [r["_geom"] for r in shapes if r["stack_lead"] and r["_geom"].geom_type != "Point"]
    assessed = ("land_value", "improvement_value", "total_value", "market_value", "tax_amount")
    return {
        "parcels": len(rows),
        "stackLeads": sum(r["stack_lead"] for r in rows),
        "owners": len(owners),
        "ownedBy": owned,
        "assessments": sum(
            r.get("roll_year") is not None and any(r.get(c) is not None for c in assessed)
            for r in rows
        ),
        "sales": sum(r.get("last_sale_year") is not None for r in rows),
        "touchingLeadPairs": sum(a.touches(b) for a, b in itertools.combinations(leads, 2)),
    }


# --- a release ---------------------------------------------------------------------------

RELEASE = "2027.01"
CREATED = "2027-01-20"
#: An invented earlier release that was deleted.
WITHDRAWN = ["2026.12"]
CREDIT = ("id", "license_class", "license_url", "attribution", "retrieved", "roll_year")
CORNERS = ("xmin", "ymin", "xmax", "ymax")
#: The terms and the upstream address of each source that a release file names.
TERMS = {
    "open": "Synthetic data. There are no use restrictions.",
    "attribution": "Synthetic data. Use it for any purpose.\nCredit: Synthetic data, Example "
    "Land Office.",
    "share-alike": "Synthetic data. Share what you derive from it under these terms.",
}
#: Names of areas. The others have none, as in a real index.
AREA_NAMES = {
    ("us", "state", "99"): "Example State",
    ("us", "county", "99001"): "Example County",
    ("us", "county", "99003"): "Sample County",
    ("us", "county", "99007"): "Commons County",
    ("us", "place", "9900100"): "Exampleton",
    ("ca", "province", "99"): "Exemple",
    ("ca", "csd", "9901001"): "Exempleville",
    ("gb", "lad", "E09999001"): "Example District",
}


def county_99007() -> list[tuple]:
    """Lattice 3 by 2 north of 99001. The parcel at (0, 0) is numbered by 99007 and lies in
    the county 99001: an area is where a parcel lies and not who numbers it."""
    rng = random.Random(SEED + 3)
    x0, y0 = -87.5, 43.205
    out = []
    for n, (j, i) in enumerate(itertools.product(range(2), range(3))):
        row = us_row(rng, n, "99001" if n == 0 else "99007", i, j)
        out.append((row | {"parcel_id": f"C-{n + 1}", "value_kind": "assessed"}, box(x0, y0, i, j)))
    return out


def release(out: Path) -> dict:
    """Writes release/ from the files of normalised/ and one share-alike jurisdiction in two
    parts, and returns what a reader should find."""
    base = out / "release"
    root = base / RELEASE
    for file in sorted((out / "normalised").rglob("*.parquet")):
        target = root / file.relative_to(out / "normalised")
        target.parent.mkdir(parents=True)
        shutil.copyfile(file, target)
    rows = finish("us", "zz", "99007", "us-zz-commons", county_99007())
    credits = [
        source_entry(s, "share-alike", 2026) for s in ("us-zz-commons", "us-zz-commons-roll")
    ]
    for part, some in enumerate((rows[:4], rows[4:])):
        write(root / "share-alike/us-zz-commons", some, "public", *credits, part=part)

    objects, areas, sources, held = [], {}, {}, {}
    files = {p.relative_to(root).as_posix(): p for p in root.rglob("part-*.parquet")}
    for path in sorted(files, key=contract.object_order):
        file = pq.ParquetFile(files[path])
        rows = held[path] = file.read().to_pylist()
        credits = json.loads(file.metadata.metadata[b"parcels:sources"])
        first = rows[0]
        place = {k: first[k] for k in ("country", "region", "jurisdiction")}
        objects.append(
            {"path": path}
            | digest(files[path])
            | {"rows": len(rows), "bbox": bounds(rows)}
            | place
            | {
                "license_class": contract.object_class(credits),
                "source_ids": sorted(c["id"] for c in credits),
                "retrieved": min(r["retrieved"] for r in rows).isoformat(),
                "roll_year": max((r["roll_year"] for r in rows if r["roll_year"]), default=None),
            }
        )
        for a in schema.areas(first["country"]):
            for row in rows:
                if code := row[a["column"]]:
                    areas.setdefault((a["country"], a["kind"], code, path), []).append(row)
        for credit in credits:
            own = sum(r["source_id"] == credit["id"] for r in rows)
            entry = sources.setdefault(
                credit["id"],
                {
                    "id": credit["id"],
                    "role": "geometry" if own else "table",
                    "coverage": {
                        "country": first["country"],
                        "region": first["region"],
                        "jurisdictions": [],
                    },
                    "license_class": credit["license_class"],
                    "license_url": credit["license_url"],
                    "license_text": TERMS[credit["license_class"]],
                    "attribution": credit["attribution"],
                    "retrieved": credit["retrieved"],
                    "roll_year": credit["roll_year"],
                    "url": f"https://example.org/parcels/{credit['id']}.zip",
                    "parcels": 0,
                },
            )
            entry["parcels"] += own or len(rows)
            if first["jurisdiction"] not in entry["coverage"]["jurisdictions"]:
                entry["coverage"]["jurisdictions"].append(first["jurisdiction"])

    index = [
        dict(zip(("country", "kind", "code", "path"), key, strict=True))
        | {"name": AREA_NAMES.get(key[:3]), "parcels": len(rows)}
        | {"bbox": dict(zip(CORNERS, bounds(rows), strict=True))}
        for key, rows in sorted(areas.items())
    ]
    table = pa.Table.from_pylist(index, schema=contract.areas_schema()).replace_schema_metadata(
        {"parcels:release": RELEASE, "parcels:release-schema": contract.version()}
    )
    pq.write_table(table, root / "areas.parquet", compression="zstd", row_group_size=ROW_GROUP)
    head = {"version": contract.version(), "release": RELEASE}
    listed = head | {"sources": [sources[s] for s in sorted(sources)]}
    dump(root / "sources.json", listed)
    (root / "ATTRIBUTION.md").write_text(contract.attribution(listed, CREATED), encoding="utf-8")
    manifest = head | {
        "created": CREATED,
        "profile": "public",
        "parcel_schema": schema.version(),
        "totals": {
            "objects": len(objects),
            "bytes": sum(o["bytes"] for o in objects),
            "rows": sum(o["rows"] for o in objects),
            "jurisdictions": len({(o["country"], o["jurisdiction"]) for o in objects}),
            "sources": len(sources),
        },
        "files": {
            "areas": {"path": "areas.parquet"}
            | digest(root / "areas.parquet")
            | {"rows": len(index)},
            "sources": {"path": "sources.json"} | digest(root / "sources.json"),
            "attribution": {"path": "ATTRIBUTION.md"} | digest(root / "ATTRIBUTION.md"),
        },
        "objects": objects,
    }
    # This synthetic release exercises every permission the gate can withhold.
    manifest["gate"] = {
        "lifted": [
            "--allow-countries ca,gb",
            "--allow-presumed",
            "--publish-organisation-names",
            "--allow-uk-sale-prices",
        ]
    }
    dump(root / "manifest.json", manifest)
    made = digest(root / "manifest.json")
    dump(
        base / "latest.json",
        head
        | {
            "manifest": f"{RELEASE}/manifest.json",
            "manifest_bytes": made["bytes"],
            "manifest_sha256": made["sha256"],
            "withdrawn": WITHDRAWN,
        },
    )

    def found(objects: list[str], rows: list[dict]) -> dict:
        used = {o for o in objects if any(r in held[o] for r in rows)}
        named = {s for o in manifest["objects"] if o["path"] in used for s in o["source_ids"]}
        keys = [r["key"] for r in rows]
        return {"objects": objects, "parcels": len(rows), "keys": keys, "sources": sorted(named)}

    county = [r for path in held for r in held[path] if r["area_county"] == "99001"]
    where = [p for c, k, code, p in sorted(areas) if (c, k, code) == ("us", "county", "99001")]
    window = [-87.4955, 43.2005, -87.4935, 43.2015]
    dump(root / "stores.json", head | {"stores": [store(county, objects, listed["sources"])]})
    return {
        "release": RELEASE,
        "withdrawn": WITHDRAWN,
        "objects": [o["path"] for o in objects],
        "rows": manifest["totals"]["rows"],
        "areaRows": len(index),
        "area": {"us/county/99001": found(where, county)},
        "bbox": {"bbox": window}
        | found(
            [o["path"] for o in objects if meets(o["bbox"], window)],
            [r for p in held for r in held[p] if meets([r["bbox"][c] for c in CORNERS], window)],
        ),
    }


def store(county: list[dict], objects: list[dict], sources: list[dict]) -> dict:
    """An invented catalogue entry: there is no such archive. It leaves out what is under
    share-alike/."""
    bound = {o["jurisdiction"] for o in objects if o["license_class"] == "share-alike"}
    rows = [r for r in county if r["jurisdiction"] not in bound]
    kept, here = len(rows), {r["jurisdiction"] for r in rows}
    # Every source of each object, table sources included.
    used = {s for o in objects if o["jurisdiction"] in here for s in o["source_ids"]}

    def credit(source: dict) -> dict:
        return {k: source[k] for k in CREDIT}

    buildings = {
        "id": "overture-buildings",
        "license_class": "share-alike",
        "license_url": "https://opendatacommons.org/licenses/odbl/1-0/",
        "attribution": "Synthetic data, in place of Overture Maps buildings",
        "retrieved": "2027-01-20",
        "roll_year": None,
    }
    sha256 = hashlib.sha256(b"no such archive").hexdigest()
    return {
        "id": "us-county-99001",
        "area": "us/county/99001",
        "path": f"stores/relate-1.7.0/us-county-99001-{sha256[:12]}.tar.gz",
        "bytes": 12345,
        "sha256": sha256,
        "relate_version": "1.7.0",
        "parcels": kept,
        "parcels_left_out": len(county) - kept,
        "relationships": {"TOUCHES": 90, "WITHIN": 20},
        "layers": [
            {
                "name": "parcels",
                "origin": f"parcels {RELEASE}",
                "nodes": kept,
                "credits": [credit(s) for s in sources if s["id"] in used],
            },
            {
                "name": "buildings",
                "origin": "overture 2026-11-18.0",
                "nodes": 20,
                "credits": [buildings],
            },
        ],
        "memory_estimate_bytes": kept * contract.MEMORY_PER_PARCEL_WITH_ADJACENCY,
    }


def digest(path: Path) -> dict:
    data = path.read_bytes()
    return {"bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}


def bounds(rows: list[dict]) -> list[float]:
    low = [min(r["bbox"][c] for r in rows) for c in CORNERS[:2]]
    return low + [max(r["bbox"][c] for r in rows) for c in CORNERS[2:]]


def meets(a: list[float], b: list[float]) -> bool:
    """Whether two boxes share a point, an edge included."""
    return a[0] <= b[2] and b[0] <= a[2] and a[1] <= b[3] and b[1] <= a[3]


# --- a raw source ------------------------------------------------------------------------

RAW_FIELDS = [
    *("PARCELID", "COFIPS", "SITEADRESS", "HOUSENO", "STREETNAME", "UNITID", "PLACENAME"),
    *("ZIPCODE", "PROPCLASS", "OWNERNME1", "OWNERNME2", "PSTLADRESS", "DEEDACRES", "ZONING"),
]


def raw_rows() -> list[tuple[dict, object]]:
    """Features in EPSG:3071: 60 m lots, four to a row, either side of a 20 m road."""

    def lot(i: int, j: int):
        x, y = 760000 + 60 * i, 290000 + 80 * j
        return shapely.box(x, y, x + 60, y + 60)

    def row(parcel, shape, number=None, owner=None, prop_class="1", **more):
        street = "ALDER ROW" if number else None
        return {
            "PARCELID": parcel,
            "COFIPS": 5.0,  # a number, which the lookup reads as "5"
            "SITEADRESS": f"{number} {street}" if number else None,
            "HOUSENO": number,
            "STREETNAME": street,
            "PLACENAME": "EXAMPLETON" if number else None,
            "ZIPCODE": "99990" if number else None,
            "PROPCLASS": prop_class,
            "OWNERNME1": owner,
            "DEEDACRES": 0.89,
            "ZONING": "R-1",
        } | more, shape

    road = shapely.box(760000, 290060, 760240, 290080)
    spur = shapely.box(760240, 290000, 760250, 290140)
    twice = row("05-0301", lot(2, 1), "109", "MORGAN SAMPLE")
    return [
        row("05-0101", lot(0, 0), "101", "JORDAN EXAMPLE", OWNERNME2="RILEY EXAMPLE",
            PSTLADRESS="PO BOX 1, EXAMPLETON"),
        row("05-0102", lot(1, 0), "103", "ALDER ROW HOLDINGS LLC", prop_class="2"),
        row("ROW", road, prop_class=None, DEEDACRES=None, ZONING=None),
        row("05-0103", lot(2, 0), "105", "TOWN OF EXAMPLE", prop_class="X"),
        # Three units on one footprint.
        *(row(f"05-0104-{u}", lot(3, 0), "107", "THE SAMPLE FAMILY TRUST", UNITID=f"UNIT {u}",
              SITEADRESS=f"107 ALDER ROW UNIT {u}") for u in (1, 2, 3)),
        # One number on two footprints.
        row("05-0201", lot(0, 1), "102", "PLACEHOLDER BAKERY INC", prop_class="2"),
        row("05-0201", shapely.box(760060, 290080, 760120, 290130), None,
            "PLACEHOLDER BAKERY INC", prop_class="2", DEEDACRES=0.74, SITEADRESS="N/A"),
        # One feature published twice.
        twice,
        twice,
        row("05-0302", lot(3, 1), "111", "NOT AVAILABLE", prop_class="9"),
        row("ROW", spur, prop_class=None, DEEDACRES=None, ZONING=None),
        row("05-0299", shapely.Polygon(), "199", "CASEY EXAMPLE"),
        # Two units that share a number and a footprint.
        *(row("05-0303", lot(0, 2), "113", "ALDER ROW HOLDINGS LLC C/O JORDAN EXAMPLE",
              UNITID=f"UNIT {u}", SITEADRESS=f"113 ALDER ROW UNIT {u}") for u in (1, 2)),
        # A county the lookup does not have.
        row("05-0304", lot(1, 2), "115", "CASEY EXAMPLE", COFIPS=7.0),
    ]  # fmt: skip


ROLL = [
    ["PARCEL_NO", "ROLL_YEAR", "OWNER", "LAND_VAL", "IMPR_VAL", "TOT_VAL", "MKT_VAL", "NET_TAX",
     "YEAR_BLT", "LIV_SQFT", "BEDRMS", "SALE_DATE", "SALE_PRICE"],
    # One number twice: `latest` takes the second row, which has the later sale.
    ["05-0101", 2026, "JORDAN EXAMPLE", 40000, 160000, 200000, 250000, 3512.25, 1931, 1650, 3,
     "04/15/2009", 99000],
    ["05-0101", 2026, "JORDAN EXAMPLE", 40000, 160000, 200000, 250000, 3512.25, 1931, 1650, 3,
     "06/30/2021", 187500],
    # Redacted here and printed in the geometry source.
    ["05-0102", 2026, "CONFIDENTIAL", 90000, 410000, 500000, 625000, 9120.00, 1988, 5200, "",
     "", ""],
    ["05-0103", 2026, "TOWN OF EXAMPLE", 0, 0, 0, "", 0, 1975, 12000, "", "", ""],
    ["05-0104-1", 2026, "THE SAMPLE FAMILY TRUST", 10000, 120000, 130000, 162500, 2301.10, 2004,
     900, 2, "03/01/2019", 121000],
    ["05-0104-2", 2026, "THE SAMPLE FAMILY TRUST", 10000, 125000, 135000, 168750, 2390.40, 2004,
     940, 2, "", ""],
    ["05-0104-3", 2026, "THE SAMPLE FAMILY TRUST", 10000, 118000, 128000, 160000, 2266.55, 2004,
     880, 1, "11/15/2023", 0],
    ["05-0201", 2026, "PLACEHOLDER BAKERY INC", 60000, 240000, 300000, 375000, 5310.00, 0, 3100,
     "", "", ""],
    ["05-0301", 2026, "MORGAN SAMPLE", 41000, 0, 41000, 51250, 725.70, "", "", "", "", ""],
    # Redacted in the geometry source and printed here.
    ["05-0302", 2026, "SAMPLE ORCHARDS LLC", 30000, 0, 30000, 37500, 531.00, "", "", "", "", ""],
    # No feature has this number, and 05-0303 has no row here.
    ["05-0999", 2026, "CASEY EXAMPLE", 1000, 0, 1000, 1250, 17.70, "", "", "", "", ""],
]  # fmt: skip


def write_gpkg(path: Path, layer: str, fields: list[str], rows, crs: str) -> None:
    data = []
    for f in fields:
        values = [r.get(f) for r, _ in rows]
        numeric = any(isinstance(v, float) for v in values)
        fill = [np.nan if v is None else v for v in values] if numeric else values
        data.append(np.array(fill, dtype="float64" if numeric else object))
    pyogrio.raw.write(
        path,
        geometry=np.array([shapely.to_wkb(g) for _, g in rows], dtype=object),
        field_data=data,
        fields=np.array(fields, dtype=object),
        layer=layer,
        driver="GPKG",
        geometry_type="Polygon",
        crs=crs,
    )


def raw(out: Path) -> None:
    (out / "raw").mkdir(parents=True)
    # Without this GDAL stamps the time of the run into the GeoPackage.
    pyogrio.set_gdal_config_options({"OGR_CURRENT_DATE": "2027-01-15T00:00:00.000Z"})
    write_gpkg(out / "raw/parcels.gpkg", "PARCELS", RAW_FIELDS, raw_rows(), "EPSG:3071")
    # Blocks in the CRS the Census Bureau uses. The lot of 05-0302 is in none of them.
    west, middle, east = -87.0545, -87.052, -87.049
    blocks = [
        ({"GEOID20": "990050001001000"}, shapely.box(west, 43.044, middle, 43.047)),
        ({"GEOID20": "990050001001001"}, shapely.box(middle, 43.044, east, 43.04535)),
        ({"GEOID20": "990050001002000"}, shapely.box(middle, 43.04535, -87.05125, 43.047)),
    ]
    write_gpkg(out / "raw/blocks.gpkg", "tabblock20", ["GEOID20"], blocks, "EPSG:4269")
    with open(out / "raw/tax-roll.csv", "w", encoding="utf-8", newline="") as f:
        csv.writer(f, lineterminator="\n").writerows(ROLL)


LICENSE = {
    "class": "open",
    "url": LICENSE_URL,
    "text": "Synthetic data. There are no use restrictions.",
    "attribution": False,
    "share-alike": False,
    "reviewed": {"by": "fixture", "on": "2027-01-15"},
}

SOURCES = {
    "parcels.json": {
        "id": "us-zz-raw-parcels",
        "coverage": {"country": "us", "region": "zz"},
        "status": "verified",
        "access": {
            "protocol": "file",
            "url": "../../../raw/parcels.gpkg",
            "format": "gpkg",
            "layer": "PARCELS",
        },
        "cadence": "annual",
        "license": LICENSE,
        "owners": {"present": True, "upstream_redaction": "NOT AVAILABLE"},
        "nulls": ["N/A"],
        "non_parcel": {"field": "PARCELID", "values": ["ROW"]},
        "conform": {
            "srs": "EPSG:3071",
            "parcel_id": "PARCELID",
            "jurisdiction": {"field": "COFIPS", "lookup": {"5": "99005"}},
            "address": "SITEADRESS",
            "number": "HOUSENO",
            "street": "STREETNAME",
            "unit": "UNITID",
            "locality": "PLACENAME",
            "postcode": "ZIPCODE",
            "use_code": "PROPCLASS",
            "use_class": {
                "field": "PROPCLASS",
                "lookup": {"1": "residential", "2": "commercial", "X": "public"},
            },
            "lot_area_m2": {"field": "DEEDACRES", "scale": 4046.8564224},
            "owner_name": "OWNERNME1",
            "owner_name_2": "OWNERNME2",
            "owner_mailing": "PSTLADRESS",
        },
        "notes": "Synthetic. Property class 9 is missing from the lookup on purpose.",
    },
    "tax-roll.json": {
        "id": "us-zz-raw-tax-roll",
        "coverage": {"country": "us", "region": "zz"},
        "status": "verified",
        "access": {"protocol": "file", "url": "../../../raw/tax-roll.csv", "format": "csv"},
        "cadence": "annual",
        "license": LICENSE,
        "owners": {"present": True, "upstream_redaction": ["CONFIDENTIAL"]},
        "joins": "us-zz-raw-parcels",
        "join_key": {"table": "PARCEL_NO", "geometry": "PARCELID"},
        "latest": "last_sale_date",
        "conform": {
            "roll_year": "ROLL_YEAR",
            "owner_name": "OWNER",
            "land_value": {"field": "LAND_VAL", "kind": "assessed"},
            "improvement_value": {"field": "IMPR_VAL", "kind": "assessed"},
            "total_value": {"field": "TOT_VAL", "kind": "assessed"},
            "value_year": "ROLL_YEAR",
            "market_value": "MKT_VAL",
            "tax_amount": "NET_TAX",
            "tax_year": "ROLL_YEAR",
            "year_built": "YEAR_BLT",
            "building_area_m2": {"field": "LIV_SQFT", "scale": 0.09290304},
            "bedrooms": "BEDRMS",
            "last_sale_date": {"field": "SALE_DATE", "format": "%m/%d/%Y"},
            "last_sale_price": "SALE_PRICE",
        },
        "notes": "Synthetic.",
    },
}

#: What conform must report for the raw source, stage by stage in the order of parcel.md.
RAW_COUNTS = {
    "features": 17,
    "nonParcels": 2,
    "missingId": 0,
    "missingJurisdiction": 1,
    "emptyGeometry": 1,
    "exactDuplicates": 1,
    "suffixedKeys": 2,
    "parcels": 12,
    "stacks": 2,
    "tableRows": 11,
    "tableRowsSuperseded": 1,
    "tableKeysAmbiguous": 0,
    "tableRowsUnmatched": 1,
    "parcelsWithoutTableRow": 2,
    "outsideEveryBlock": 1,
}

#: The keys conform must write for the raw source, with owner_kind and the owner_name of the
#: public profile.
RAW_PARCELS = {
    f"us/99005/05-{number}": {"owner_kind": kind, "owner_name": name}
    for number, kind, name in (
        ("0101", "individual", None),
        ("0102", "unknown", None),
        ("0103", "government", "TOWN OF EXAMPLE"),
        ("0104-1", "individual", None),
        ("0104-2", "individual", None),
        ("0104-3", "individual", None),
        ("0201", "company", "PLACEHOLDER BAKERY INC"),
        ("0201#2", "company", "PLACEHOLDER BAKERY INC"),
        ("0301", "individual", None),
        ("0302", "unknown", None),
        ("0303", "individual", None),
        ("0303#2", "individual", None),
    )
}


def dump(path: Path, value) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    text = json.dumps(value, indent=2, ensure_ascii=False) + "\n"
    path.write_text(text, encoding="utf-8")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", type=Path, default=HERE, help="where to write (default: here)")
    out = parser.parse_args().out
    for part in ("normalised", "full", "raw", "sources", "release"):
        shutil.rmtree(out / part, ignore_errors=True)
    counts = normalised(out)
    found = release(out)
    raw(out)
    for name, record in SOURCES.items():
        dump(out / "sources/us/zz" / name, record)
    conform = {"raw": RAW_COUNTS, "parcels": RAW_PARCELS}
    dump(out / "expected.json", {"import": counts, "conform": conform, "release": found})


if __name__ == "__main__":
    main()
