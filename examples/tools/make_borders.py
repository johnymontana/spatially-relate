#!/usr/bin/env python3
"""Trim Natural Earth's countries to what the "Borders" store keeps.

Natural Earth's 1:110m `admin_0_countries` layer is public domain
(https://www.naturalearthdata.com/about/terms-of-use/). It carries about
170 attributes per country; the store needs seven. This writes a GeoJSON
whose feature id is the country's `ADM0_A3` code (unique in the layer,
unlike `ISO_A3`) and whose properties are camelCase, as the rest of the
showcase's are.

Usage: make_borders.py <ne_110m_admin_0_countries.geojson> <out.geojson>
"""

import json
import sys


def trim(source):
    features = []
    for f in source["features"]:
        p = f["properties"]
        features.append(
            {
                "type": "Feature",
                "id": p["ADM0_A3"],
                "geometry": f["geometry"],
                "properties": {
                    "name": p["NAME"],
                    "nameLong": p["NAME_LONG"],
                    "continent": p["CONTINENT"],
                    "subregion": p["SUBREGION"],
                    "population": int(p["POP_EST"]),
                    "gdpMd": int(p["GDP_MD"]),
                    "income": p["INCOME_GRP"],
                },
            }
        )
    ids = [f["id"] for f in features]
    if len(set(ids)) != len(ids):
        raise SystemExit("ADM0_A3 is not unique in this file: it cannot key the countries")
    return {"type": "FeatureCollection", "features": features}


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    with open(sys.argv[1], encoding="utf-8") as f:
        out = trim(json.load(f))
    with open(sys.argv[2], "w", encoding="utf-8") as f:
        json.dump(out, f, separators=(",", ":"))
    print("wrote", len(out["features"]), "countries to", sys.argv[2])
