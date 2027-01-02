"""Bounded public survey discovery. A plan is an unsigned, replayable inventory."""
import concurrent.futures
import hashlib
import json
import re
import subprocess
import tempfile
from pathlib import Path
from urllib.parse import urlencode, urlsplit, urljoin
from urllib.request import HTTPRedirectHandler, build_opener

ROOT = "https://prd-tnm.s3.amazonaws.com/StagedProducts/Elevation/"
PROJECT = ROOT + "1m/Projects/"
TNM = "https://tnmaccess.nationalmap.gov/api/v1/products"
SEARCH = "https://planetarycomputer.microsoft.com/api/stac/v1/search"
TILE = re.compile(r"USGS_1M_(\d+)_x(\d+)y(\d+)_([\w.-]+)\.tif")
LAYERS = {"naip": ["image"], "sentinel-2-l2a": ["B02", "B03", "B04", "B08", "SCL"]}


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def read(url, limit=16 << 20):
    if url.split("?")[0] not in (TNM, SEARCH) and not url.startswith(ROOT):
        raise ValueError("Unsupported metadata provider")
    try:
        with build_opener(NoRedirect).open(url, timeout=12) as response:
            raw = response.read(limit + 1)
    except OSError:
        raise OSError("Survey metadata unavailable") from None
    if len(raw) > limit:
        raise ValueError("Metadata byte budget exceeded")
    return raw


def products(bbox, fetch=read):
    offset = 0
    for _ in range(100):
        query = dict(datasets="Digital Elevation Model (DEM) 1 meter",
                     bbox=",".join(map(str, bbox)), max=100, offset=offset)
        page = json.loads(fetch(TNM + "?" + urlencode(query)))
        rows = page["items"]
        for row in rows:
            yield row["downloadURL"].split("?")[0]
        offset += len(rows)
        if offset >= int(page["total"]):
            return
        if not rows:
            raise OSError("Incomplete product search")
    raise OSError("National Map page budget exceeded")


def surveys(sheet, bbox, fetch=read):
    if not re.fullmatch(r"[ns]\d\d[ew]\d{3}", sheet):
        raise ValueError("Invalid spatial metadata sheet")
    url = f"{ROOT}13/TIFF/current/{sheet}/USGS_13_{sheet}.gpkg"
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / "meta.gpkg"
        path.write_bytes(fetch(url))
        data = subprocess.check_output(["ogrinfo", "-ro", "-if", "GPKG", "-json", "-features",
                                        "-geom=NO", "-spat", *map(str, bbox), str(path)])
    for layer in json.loads(data)["layers"]:
        for feature in layer["features"]:
            p = feature["properties"]
            yield p["workpackage"], [p[k].replace("/", "-") for k in ("collect_start", "collect_end")]


def resolve(spec, fetch=read, lookup=surveys):
    bbox, projects = spec["bbox"], spec["priority"]
    dates = dict(lookup(spec["sheet"], bbox, fetch))
    cells = {tuple(pair) for pair in spec["cells"]}
    indexed, mode = set(), "National Map"
    try:
        indexed = set(products(bbox, fetch))
    except (OSError, KeyError, ValueError):
        mode = "spatial metadata + inventories"
    # Augment successful TNM searches too. Search can return only the latest revision.
    for name in projects:
        if name in dates and re.fullmatch(r"[\w-]+", name):
            lines = fetch(f"{PROJECT}{name}/0_file_download_links.txt").decode().splitlines()
            indexed.update(line.strip().split("?")[0] for line in lines)
    result = []
    for url in sorted(indexed):
        item = TILE.fullmatch(url.rsplit("/", 1)[-1])
        if not item:
            continue
        zone, x, y = map(int, item.groups()[:3])
        name = item[4]
        if (name not in projects or (x, y) not in cells or zone != spec["zone"]
                or url != f"{PROJECT}{name}/TIFF/{item[0]}"):
            continue
        result.append(dict(survey=name, zone=zone, cell=[x, y], url=url, acquired=dates.get(name)))
    result.sort(key=lambda x: (projects.index(x["survey"]), x["cell"]))
    missing = sorted(cells - {tuple(obj["cell"]) for obj in result})
    return mode, result, [f"DEM x{x}y{y}" for x, y in missing]


def images(collection, bbox, dates, fetch=read):
    params = dict(collections=collection, bbox=",".join(map(str, bbox)), datetime=dates, limit=40)
    next_url = SEARCH + "?" + urlencode(params)
    items = {}
    for _ in range(50):
        if next_url.split("?")[0] != SEARCH:
            raise ValueError("Invalid pagination host")
        page = json.loads(fetch(next_url))
        for item in page["features"]:
            p = item["properties"]
            assets = {}
            for key in LAYERS[collection]:
                a = item["assets"].get(key, {})
                url = urlsplit(a.get("href", ""))
                if url.scheme != "https" or not url.netloc.endswith(".blob.core.windows.net") or url.username:
                    continue
                assets[key] = dict(url=url._replace(query="", fragment="").geturl(),
                                   bands=[v["name"] for v in a.get("eo:bands", [])],
                                   gsd=a.get("gsd", p.get("gsd")), size=a.get("file:size"))
            items[item["id"]] = dict(id=item["id"], collection=collection, bbox=item["bbox"],
                                     date=p["datetime"], assets=assets,
                                     missing=sorted(set(LAYERS[collection]) - assets.keys()))
        link = next((x for x in page["links"] if x["rel"] == "next"), None)
        if not link:
            return sorted(items.values(), key=lambda r: (r["date"], r["id"]), reverse=True)
        next_url = urljoin(SEARCH, link["href"])
    raise ValueError("STAC page budget exceeded")


def plan(spec, cache, *, live=False, fetch=read, lookup=surveys, head=None):
    key = hashlib.sha256(json.dumps(spec, sort_keys=True).encode()).hexdigest()
    cache = Path(cache)
    if not live:
        data = json.loads(cache.read_text())
        if data["recipe"] != key:
            raise ValueError("Inventory is for a different recipe")
        return data
    if head is None:
        from .transfer import headers as head
    mode, tiles, gaps = resolve(spec, fetch, lookup)

    def inspect(tile):
        size, tag = head(tile["url"])
        tag = tag.strip('"') if tag else None
        tile.update(size=size, revision=tag)
        if not tag:
            gaps.append("Missing object revision " + tile["url"].rsplit("/", 1)[1])
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        list(pool.map(inspect, tiles))
    scenes = []
    for query in spec["imagery"]:
        rows = images(query["collection"], query["bbox"], query["dates"], fetch)
        if not rows:
            gaps.append(f"No imagery for {query['collection']} {query['bbox']}")
        scenes.extend(rows)
    for scene in scenes:
        gaps.extend(scene["id"] + "/" + k for k in scene["missing"])
    sizes = {x["url"]: x["size"] for x in tiles}
    sizes.update({a["url"]: a["size"] for row in scenes for a in row["assets"].values()})
    data = dict(recipe=key, search=mode, priority=spec["priority"], tiles=tiles, scenes=scenes,
                gaps=sorted(gaps), knownObjectBytes=sum(s or 0 for s in sizes.values()),
                unknownSizes=sum(s is None for s in sizes.values()))
    cache.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode="w", dir=cache.parent, delete=False) as f:
        json.dump(data, f, indent=2)
        f.write("\n")
    Path(f.name).replace(cache)
    return data
