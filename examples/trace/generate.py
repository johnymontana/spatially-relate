"""Rebuild the wholly fictional equatorial ladder. Only regeneration needs pyosmium."""
import csv
from pathlib import Path
import osmium

HERE = Path(__file__).resolve().parent
with osmium.SimpleWriter(str(HERE / "ladder.osm.pbf"), overwrite=True) as writer:
    for i in range(12):
        writer.add_node(osmium.osm.mutable.Node(id=i+1, location=(0.001*(i % 6), 0.00016*(i//6))))
    for key, nodes in [(1, list(range(1, 7))), (2, list(range(12, 6, -1)))]:
        writer.add_way(osmium.osm.mutable.Way(id=key, nodes=nodes,
                       tags={"highway":"primary", "oneway":"yes"}))
    for i in range(1, 7):
        writer.add_way(osmium.osm.mutable.Way(id=10+i, nodes=[i,i+6], tags={"highway":"residential"}))

with (HERE / "fixes.csv").open("w", newline="") as f:
    out = csv.writer(f, lineterminator="\n")
    out.writerow(["second","longitude","latitude"])
    for i, offset in enumerate([0, -4, 2, 13, 7, 2, -2, 0, 12, 1, 0]):
        out.writerow([i*5, f"{0.00005+i*0.00049:.6f}", f"{offset/110574:.6f}"])
