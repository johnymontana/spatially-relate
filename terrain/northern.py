"""Class-only FIA checks and public Sentinel-2 L2A true-colour windows."""

from base64 import b64decode
from hashlib import sha256
from io import BytesIO
import json
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory
from urllib.request import build_opener

from PIL import Image
from pyproj import Transformer

from .catalog import NoRedirect
from .imageserver import dimensions
from .projected import OPTIONS

FIA = "https://imagery.geoplatform.gov/iipp/rest/services/Lands_Realty/USFS_EDW_ForestOwnership_CONUS/ImageServer"
SCENE = "https://sentinel-cogs.s3.us-west-2.amazonaws.com/sentinel-s2-l2a-cogs/"
LABELS = ("Family", "Corporate", "TIMO/REIT", "Other Private", "Federal", "State", "Local", "Tribal")


def _fetch(url):
    with build_opener(NoRedirect).open(url, timeout=45) as response:
        data = response.read(1_000_001)
    if len(data) > 1_000_000:
        raise ValueError("Oversize sample")
    return data


def classify(legend, png):
    """Match the rendered neighbourhood against the provider's current key."""
    entries = json.loads(legend)["layers"][0]["legend"]
    if tuple(e["label"] for e in entries) != LABELS:
        raise ValueError("Review changed forest legend")
    colours = {}
    for e in entries:
        img = Image.open(BytesIO(b64decode(e["imageData"], validate=True)), formats=["PNG"])
        if max(img.size) > 128:
            raise ValueError("Unexpected symbol")
        rgb = img.convert("RGBA").getpixel((img.width // 2, img.height // 2))
        if rgb in colours or rgb[-1] != 255:
            raise ValueError("Ambiguous forest key")
        colours[rgb] = e["label"]
    image = Image.open(BytesIO(png), formats=["PNG"])
    if image.size != (11, 11):
        raise ValueError("Unexpected pixel window")
    samples = image.convert("RGBA").getcolors()
    if len(samples) != 1:
        return None
    return colours.get(samples[0][1])


def forest_class(x, y, epsg, fetch=_fetch):
    """Consensus only, with unknown on gaps and mixed edges. Never fetch parcels."""
    x, y = Transformer.from_crs(epsg, 3857, always_xy=True).transform(x, y, errcheck=True)
    x, y = round(x), round(y)
    meta = json.loads(fetch(FIA + "?f=json"))
    if (not meta.get("allowCopy") or not meta.get("allowAnalysis")
            or "RDS-2020-0044" not in meta["description"]):
        raise ValueError("Review class source and terms")
    key = fetch(FIA + "/legend?f=json")
    url = (FIA + f"/exportImage?bbox={x-150},{y-150},{x+150},{y+150}&bboxSR=3857"
           "&imageSR=3857&size=11,11&format=png32&interpolation=RSP_NearestNeighbor&f=image")
    data = fetch(url)
    return dict(category=classify(key, data), edition="RDS-2020-0044",
                url=url, legendSHA256=sha256(key).hexdigest(), imageSHA256=sha256(data).hexdigest())


def validate_scene(info):
    bands = info["bands"]
    if ([b["colorInterpretation"] for b in bands] != ["Red", "Green", "Blue"]
            or any(b["type"] != "Byte" or b.get("noDataValue") != 0 for b in bands)
            or info["geoTransform"][1:] != [10, 0, info["geoTransform"][3], 0, -10]):
        raise ValueError("Expected a 10 m TCI with zero no-data")


def sentinel(scene, bounds, epsg, spacing=10):
    """Return an aligned UTM RGB PNG, retaining transparent gaps."""
    if not re.fullmatch(r"S2[ABC]_\d{2}[A-Z]{3}_\d{8}_\d_L2A", scene):
        raise ValueError("Invalid Sentinel scene identifier")
    _, tile, date, *_ = scene.split("_")
    url = SCENE + f"{int(tile[:2])}/{tile[2]}/{tile[3:]}/{date[:4]}/{int(date[4:6])}/{scene}/TCI.tif"
    h, w = dimensions(bounds, spacing)
    if not isinstance(epsg, int) or not 26901 <= epsg <= 26923:
        raise ValueError("Expected NAD83 UTM target")
    src = "/vsicurl/" + url
    info = json.loads(subprocess.check_output(["gdalinfo", *OPTIONS, "-json", src]))
    validate_scene(info)
    with TemporaryDirectory() as folder:
        out = Path(folder) / "colour.tif"
        subprocess.run(["gdalwarp", *OPTIONS, "-q", "-r", "bilinear", "-srcnodata", "0 0 0",
                        "-t_srs", f"EPSG:{epsg}", "-te", *map(str, bounds), "-ts", str(w), str(h),
                        "-dstalpha", src, out], check=True, timeout=160)
        data = subprocess.check_output(["gdal_translate", "-q", "-of", "PNG", str(out), "/vsistdout/"])
    image = Image.open(BytesIO(data), formats=["PNG"])
    if image.mode != "RGBA" or image.size != (w, h) or not image.getchannel("A").getbbox():
        raise ValueError("Empty or misregistered image")
    return data, dict(url=url, bounds=bounds, epsg=epsg, spacing=spacing, sha256=sha256(data).hexdigest())



def trail_display(bounds, epsg, *, fetch=None):
    """Request server-densified display paths, never replace measured geometry."""
    from .vectors import arcgis, read

    def display(url):
        return (fetch or read)(url.replace("returnTrueCurves=true", "returnTrueCurves=false"))

    fields = "globalid trail_name trail_cn trail_no bmp emp segment_length admin_org managing_org".split()
    result = arcgis("nfs-trails", bounds, epsg, fields, fetch=display)
    if result["unsupported"]:
        raise ValueError("Missing display path")
    return dict(result, geometryMode="server-densified")
