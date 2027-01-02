"""Clockwise true bearings on WGS84 and a local east, up, south rendering frame."""
import math

from pyproj import Geod, Proj, Transformer

EARTH = Geod(ellps="WGS84")


def inverse(origin, target):
    azi, _, metres = EARTH.inv(*origin, *target)
    if not math.isfinite(metres) or metres <= 0:
        raise ValueError("Expected distinct geographic positions")
    return azi % 360, metres


def forward(origin, true_deg, distance_m):
    if distance_m < 0:
        raise ValueError("Negative distance")
    lon, lat, _ = EARTH.fwd(*origin, true_deg, distance_m)
    if not math.isfinite(lon + lat):
        raise ValueError("Invalid geographic position")
    return lon, lat


def scene(position, origin):
    x, y, z = (a-b for a,b in zip(position, origin, strict=True))
    return x, z, -y


def grid_to_true(degrees, convergence):
    return (degrees + convergence) % 360


class Frame:
    def __init__(self, epsg):
        self.map = Proj(epsg)
        if not self.map.crs.is_projected or self.map.crs.axis_info[0].unit_name != "metre":
            raise ValueError("Require projected metres")
        self.transform = Transformer.from_crs(4326, epsg, always_xy=True)

    def en(self, lon_lat):
        return self.transform.transform(*lon_lat, errcheck=True)

    def geographic(self, east_north):
        return self.transform.transform(*east_north, direction="INVERSE", errcheck=True)

    def convergence(self, lon_lat):
        return self.map.get_factors(*lon_lat, errcheck=True).meridian_convergence
