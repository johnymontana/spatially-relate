"""Check the same revisioned inputs in a desktop exchange format."""

import json
import sys
from pathlib import Path

import geopandas as gpd
import pyogrio

from corpus import ROOT, read


def verify(folder):
    folder.mkdir()
    index = json.loads((ROOT / "packs/sha256.json").read_text())
    for filename, expected in index.items():
        pack = read(ROOT / "packs" / filename, expected)
        local = pack["frame"] == "Lab"
        # Local facility coordinates have no geographic tie. Preserve the explicit frame.
        output = folder / filename.replace(".json", ".gpkg")
        for layer, rows in pack["layers"].items():
            key, title, geometry = zip(*rows)
            geo = gpd.GeoSeries.from_wkt(geometry, crs=None if local else "OGC:CRS84")
            frame = gpd.GeoDataFrame(
                {
                    "source_id": key,
                    "name": title,
                    "frame": pack["frame"],
                    "edition": pack["revision"],
                },
                geometry=geo,
            )
            pyogrio.write_dataframe(frame, output, layer=layer, driver="GPKG")
            back = pyogrio.read_dataframe(output, layer=layer)
            if not local:
                assert back.crs.equals(geo.crs, ignore_axis_order=True)
            assert back.drop(columns="geometry").to_dict("records") == frame.drop(
                columns="geometry"
            ).to_dict("records")
            assert back.geom_equals(frame).all()
        print(output.name, len(pack["layers"]), "layers verified")


if __name__ == "__main__":
    verify(Path(sys.argv[1]))
