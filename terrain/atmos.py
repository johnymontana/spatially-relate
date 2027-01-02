"""NOAA HRRR CONUS surface GRIB2 windows and GOES GLM L2 flash records.

No implicit network access. Only fetch_hrrr and fetch_glm contact the archives.
All time arguments are offset-aware, returned dates are UTC.
"""
from datetime import datetime, timedelta, timezone
from hashlib import sha256
import math
import re

import numpy as np
from pyproj import Proj

from .frame import Frame
from .transfer import _metadata, _read

HOUR = timedelta(hours=1)
HRRR = "https://noaa-hrrr-bdp-pds.s3.amazonaws.com"
# Index level, GRIB category and parameter (discipline 0), ecCodes units.
FIELDS = {
    "TMP": ("2 m above ground", 0, 0, "K"),
    "RH": ("2 m above ground", 1, 1, "%"),
    "UGRD": ("10 m above ground", 2, 2, "m s**-1"),
    "VGRD": ("10 m above ground", 2, 3, "m s**-1"),
    "GUST": ("surface", 2, 22, "m s**-1"),
    "APCP": ("surface", 1, 8, "kg m**-2"),
}


def utc(value):
    if isinstance(value, str):
        value = datetime.fromisoformat(value)
    if value.utcoffset() is None:
        raise ValueError("Missing time zone")
    return value.astimezone(timezone.utc)


def iso(value):
    return utc(value).isoformat().replace("+00:00", "Z")


def hour(value):
    value = utc(value)
    if value.minute or value.second or value.microsecond:
        raise ValueError("Expected an hourly cycle")
    return value


def cycle_for_rain(valid):
    """An APCP hour 1 total ending at valid, including midnight rollover."""
    return hour(valid) - HOUR


def _forecast(cycle, lead):
    if type(lead) is not int or not 0 <= lead <= 48:
        raise ValueError("Invalid forecast hour")
    return hour(cycle) + lead * HOUR


def hrrr_url(cycle, lead):
    cycle = hour(cycle)
    _forecast(cycle, lead)
    return f"{HRRR}/hrrr.{cycle:%Y%m%d}/conus/hrrr.t{cycle:%H}z.wrfsfcf{lead:02d}.grib2"


def glm_url(key):
    match = re.fullmatch(
        r"GLM-L2-LCFA/\d{4}/\d{3}/\d{2}/OR_GLM-L2-LCFA_G(1[6789])_s\d{14}_e\d{14}_c\d{14}\.nc",
        key,
    )
    if not match:
        raise ValueError("Expected an unsigned GLM L2 archive key")
    return f"https://noaa-goes{match[1]}.s3.amazonaws.com/{key}"


def _step(code, lead):
    if code == "APCP":
        if lead != 1:
            raise ValueError("Prior rain requires the previous cycle's hour 1 accumulation")
        return "0-1 hour acc fcst"
    return f"{lead} hour fcst" if lead else "anl"


def ranges(index, total_bytes, cycle, lead, fields):
    """Exact variable, level and interval selection, returned as [start, end)."""
    cycle = hour(cycle)
    _forecast(cycle, lead)
    if not fields or len(set(fields)) != len(fields) or not set(fields) <= FIELDS.keys():
        raise ValueError("Unsupported or repeated field")
    wanted = {(name, FIELDS[name][0], _step(name, lead)) for name in fields}
    lines = index.splitlines()
    if not 1 <= len(lines) <= 4096:
        raise ValueError("Invalid index size")
    offsets = []
    selected = {}
    for i, line in enumerate(lines):
        parts = line.split(":")
        if len(parts) < 7 or parts[0] != str(i + 1) or parts[2] != f"d={cycle:%Y%m%d%H}":
            raise ValueError("Missing record or wrong cycle")
        offset = int(parts[1])
        if not (0 <= offset < total_bytes) or (offset <= offsets[-1] if offsets else offset != 0):
            raise ValueError("Invalid GRIB offset")
        offsets.append(offset)
        if tuple(parts[3:6]) in wanted:
            if parts[3] in selected:
                raise ValueError("Ambiguous message")
            selected[parts[3]] = i
    if set(selected) != set(fields):
        raise ValueError("Incomplete atmospheric interval")
    offsets.append(total_bytes)
    return {field: (offsets[i], offsets[i + 1]) for field, i in selected.items()}


def _small(url, maximum):
    _, blob = _read(url, limit=maximum + 1)
    if not 0 < len(blob) <= maximum:
        raise ValueError("Invalid archive member size")
    return blob


def fetch_glm(key):
    return _small(glm_url(key), 16 << 20)


def fetch_hrrr(cycle, lead, fields):
    """Read one cycle with a shared strong validator and verify each message."""
    url = hrrr_url(cycle, lead)
    index = _small(url + ".idx", 512 << 10)
    total, etag = _metadata(url)
    if not total or not etag:
        raise ValueError("Unverifiable GRIB object")
    windows = ranges(index.decode("ascii"), total, cycle, lead, fields)
    receipt = dict(url=url, indexSha256=sha256(index).hexdigest(), size=total,
                   cycleUtc=iso(cycle), leadHour=lead, validUtc=iso(_forecast(cycle, lead)),
                   messages={})
    records = {}
    for name, (a, b) in windows.items():
        if b - a > 16 << 20:
            raise ValueError("Message exceeds byte budget")
        _, content = _read(url, window=(a, total, etag), limit=b - a)
        if (len(content) != b - a or content[:4] != b"GRIB" or content[7] != 2 or
                int.from_bytes(content[8:16], "big") != len(content) or content[-4:] != b"7777"):
            raise ValueError("Incomplete GRIB2 message")
        records[name] = content
        receipt["messages"][name] = dict(start=a, endExclusive=b, level=FIELDS[name][0],
                                         step=_step(name, lead), sha256=sha256(content).hexdigest())
    return receipt, records


def rotate(u, v, convergence_deg):
    """Grid to earth for a clockwise grid-north bearing. Negate to reverse."""
    theta = np.deg2rad(convergence_deg)
    c, s = np.cos(theta), np.sin(theta)
    return u * c + v * s, v * c - u * s


def _check(get, name, cycle, lead):
    valid = _forecast(cycle, lead)
    _step(name, lead)
    level, category, number, units = FIELDS[name]
    rain = name == "APCP"
    expected = {
        "discipline": 0, "parameterCategory": category, "parameterNumber": number,
        "typeOfLevel": "surface" if level == "surface" else "heightAboveGround",
        "level": 0 if level == "surface" else int(level.split()[0]), "units": units,
        "dataDate": int(cycle.strftime("%Y%m%d")), "dataTime": cycle.hour * 100,
        "validityDate": int(valid.strftime("%Y%m%d")), "validityTime": valid.hour * 100,
        "stepType": "accum" if rain else "instant", "stepUnits": 1,
        "startStep": 0 if rain else lead, "endStep": lead, "gridType": "lambert",
        "iScansNegatively": 0, "jScansPositively": 1, "jPointsAreConsecutive": 0,
        "alternativeRowScanning": 0, "DxInMetres": 3000, "DyInMetres": 3000,
        "Nx": 1799, "Ny": 1059, "numberOfPoints": 1799 * 1059,
    }
    for key, value in expected.items():
        if get(key) != value:
            raise ValueError(f"Invalid HRRR {name} {key}")


def _read_message(content, name, cycle, lead):
    import eccodes as ec

    msg = ec.codes_new_from_message(content)
    try:
        def get(key):
            return ec.codes_get(msg, key)
        _check(get, name, cycle, lead)
        grid = tuple(get(k) for k in (
            "radius", "Latin1InDegrees", "Latin2InDegrees", "LoVInDegrees",
            "LaDInDegrees", "longitudeOfFirstGridPointInDegrees",
            "latitudeOfFirstGridPointInDegrees", "uvRelativeToGrid"))
        values = ec.codes_get_values(msg)
        values[~np.isfinite(values) | (values == get("missingValue"))] = np.nan
        return grid, values
    finally:
        ec.codes_release(msg)


def _project(grid, frame, x, y):
    radius, p1, p2, lo, lat, lon0, lat0, relative = grid
    if relative not in (0, 1):
        raise ValueError("Unknown wind frame")
    native = Proj(proj="lcc", R=radius, lat_1=p1, lat_2=p2, lon_0=lo, lat_0=lat)
    west, south = native(lon0, lat0, errcheck=True)
    lon, lat = frame.geographic((x, y))
    e, n = native(lon, lat, errcheck=True)
    i, j = np.floor((e-west)/3000 + .5), np.floor((n-south)/3000 + .5)
    if np.any((i < 0) | (i >= 1799) | (j < 0) | (j >= 1059)):
        raise ValueError("Window outside the HRRR grid")
    resolved = native(west + i*3000, south + j*3000, inverse=True, errcheck=True)
    gamma = native.get_factors(*resolved, errcheck=True).meridian_convergence if relative else 0
    return (j*1799 + i).astype(int), gamma, frame.convergence((lon, lat))


def _pixels(values):
    return [round(float(v), 5) if math.isfinite(v) else None for v in values]


def surface(valid, messages, *, epsg, nw, shape, cell_m):
    """Sample a centre-anchored north-first grid. Rain may be absent."""
    valid = hour(valid)
    rows, cols = shape
    if not (0 < rows and 0 < cols and rows * cols <= 1_000_000 and
            cell_m > 0 and all(map(math.isfinite, (*nw, cell_m)))):
        raise ValueError("Invalid output grid")
    frame = Frame(epsg)
    x = np.tile(nw[0] + cell_m * np.arange(cols), rows)
    y = np.repeat(nw[1] - cell_m * np.arange(rows), cols)
    values = {}
    grid = None
    for name in FIELDS:
        if name == "APCP" and name not in messages:
            values[name] = np.full(rows * cols, np.nan)
            continue
        if name not in messages:
            raise ValueError("Incomplete HRRR analysis")
        lead = int(name == "APCP")
        source, data = _read_message(messages[name], name, valid - lead * HOUR, lead)
        if grid is None:
            grid = source
            indices, gamma, target = _project(grid, frame, x, y)
        if grid != source:
            raise ValueError("Mismatched HRRR grids or wind frames")
        values[name] = data[indices]
    east, north = rotate(values["UGRD"], values["VGRD"], gamma)
    u, v = rotate(east, north, -target)
    rain, rh = values["APCP"], values["RH"]
    rain[rain < 0] = np.nan
    rh[(rh < 0) | (rh > 100)] = np.nan
    fields = dict(tempC=values["TMP"] - 273.15, rhPct=rh, gustMs=values["GUST"],
                  eastMs=east, northMs=north, uMs=u, vMs=v, rainMm=rain)
    return dict(validUtc=iso(valid), rainStartUtc=iso(cycle_for_rain(valid)),
                rainEndUtc=iso(valid), complete=all(np.isfinite(a).all() for a in fields.values()),
                **{name: _pixels(a) for name, a in fields.items()})


def flash_rows(names, origin, offsets, frame, centre, radius_m):
    """Filter quality-zero records on a metre frame. Keep negative time offsets."""
    first, last = offsets
    rows = []
    for fid, q, lat, lon, a, b in zip(*names, first, last, strict=True):
        if not all(np.isfinite([fid, q, lat, lon, a, b])) or q != 0:
            continue
        if not (0 <= fid < 65536 and fid == int(fid) and -90 <= lat <= 90 and
                -180 <= lon <= 180 and -5 <= a <= b <= 20):
            continue
        x, y = frame.en((lon, lat))
        delta = math.dist((x, y), centre)
        if delta <= radius_m:
            ms = round(a * 1000)
            timestamp = origin + timedelta(milliseconds=ms)
            rows.append(dict(id=f"{origin:%Y%m%dT%H%M%SZ}-{int(fid)}", quality=0,
                             x=round(x, 2), y=round(y, 2), distanceM=round(delta, 2),
                             lat=round(float(lat), 7), lon=round(float(lon), 7),
                             utc=timestamp.isoformat(timespec="milliseconds").replace("+00:00", "Z"),
                             offsetMs=ms, lastOffsetMs=round(b * 1000)))
    if len({r["id"] for r in rows}) != len(rows):
        raise ValueError("Duplicate flash id")
    return sorted(rows, key=lambda row: (row["offsetMs"], row["id"]))


def glm(content, key, *, epsg, centre, radius_m):
    """Read packed unsigned time offsets and CF masks from one 20-second file."""
    from netCDF4 import Dataset

    glm_url(key)
    if (not 0 < len(content) <= 16 << 20 or not 0 < radius_m <= 1_000_000
            or len(centre) != 2 or not all(map(math.isfinite, centre))):
        raise ValueError("Invalid GLM window")
    with Dataset("memory", memory=content) as dataset:
        start, end = utc(dataset.time_coverage_start), utc(dataset.time_coverage_end)
        base = start.strftime("GLM-L2-LCFA/%Y/%j/%H/OR_GLM-L2-LCFA_")
        if (dataset.dataset_name != key.split("/")[-1] or
                not key.startswith(base + dataset.platform_ID + start.strftime("_s%Y%j%H%M%S")) or
                end - start != timedelta(seconds=20) or
                end.strftime("_e%Y%j%H%M%S") not in key or
                len(dataset.dimensions["number_of_flashes"]) > 100000):
            raise ValueError("Unexpected or incomplete GLM granule")

        def column(name, units):
            var = dataset["flash_" + name]
            if var.dimensions != ("number_of_flashes",) or var.units != units:
                raise ValueError("Unexpected GLM field")
            return np.ma.filled(var[:].astype(float), np.nan)

        names = [column("id", "1"), column("quality_flag", "1"),
                 column("lat", "degrees_north"), column("lon", "degrees_east")]
        seconds = "seconds since " + start.strftime("%Y-%m-%d %H:%M:%S.000")
        offsets = [column("time_offset_of_" + edge + "_event", seconds)
                   for edge in ("first", "last")]
        return flash_rows(names, start, offsets, Frame(epsg), centre, radius_m)
