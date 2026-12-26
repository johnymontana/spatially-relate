# Replay a warehouse inspection

Use this **simulation only** with the repository's synthetic warehouse.
No code connects to ROS, a robot or its actuators. The Python exercise
reads a local graph, writes a new directory and reports proposals.
It has no mechanism to send a goal. The recorded values are for teaching.

From the repository root with Relate and Python 3.10+ installed, use a
scratch warehouse and a fresh output directory.

```sh
pip install -e 'examples/py[geo]' pytest
sh examples/tools/build_data.sh warehouse
python examples/tools/warehouse_handoff.py examples/data/warehouse /tmp/warehouse-demo
python -m pytest examples/tools/test_warehouse_handoff.py
```

The build command regenerates the example store. Skip it if you have
already built this store. Run the exporter with a different output
directory for each experiment. The files contain local coordinates,
shelf IDs and poses. Keep them in the simulator workspace.

```sh
PYTHONPATH=examples/tools python - <<'PY'
import json
from pathlib import Path
from warehouse_handoff import exercise
root = Path("/tmp/warehouse-demo")
expected = json.loads((root / "replay.json").read_text())
graph = json.loads((root / "graph.geojson").read_text())
assert expected == exercise(graph)
print(expected["mission"]["task"], expected["result"]["segments"])
PY
```

## What the two files mean

`graph.geojson` follows the [Nav2 Route Server graph example](https://github.com/ros-navigation/navigation2/blob/main/nav2_route/graphs/sample_graph.geojson)
(shape checked against blob `162a1a88884b029b4c30ded00ebc504542f520a1`).
Node points use numeric `id` and `frame: map`. Each directed MultiLineString
has its own `id`, `startid` and `endid`. IDs are deterministic for one
snapshot. Retain `metadata.source` for stable waypoint and lane keys across
revisions. No latitude/longitude or EPSG:3857 interpretation is valid.
This is the Route Server's **local** convention. Do not add it as a
geographic layer. Tests exercise an in-process simulator. No ROS build
or physical controller has been qualified here.

The `warehouse-route/1` envelope includes a SHA-256 revision over sorted
JSON before the revision field is added. It detects accidental drift and
does not authenticate external input. Only use locally generated files.
Lengths come from `LANE` in metres. The exercise assumes 1.4 m wide
aisles, a 1.2 m wide lift, 2 m overhead clearance and a nominal 0.8 m/s
speed cap. All robot dimensions, timings and clearances are synthetic.
A `reserve-lift` action is declarative metadata for this simulator.
A lift has identical plan coordinates on two floors and a 3.5 m vertical
cost. An ordinary 2D shortest path cannot enforce this rule. No Nav2
action plugins or operations are configured.

`replay.json` includes the graph, stamped pose, robot dimensions,
task and asset keys, time bounds, simulated proposals, reservations and
closure evidence. `check-reader-7` proposes `dock1>a0b0`, `a0b0>a0b1`
and `a0b1>upper`. The shelf lookup uses the stored `NEAREST_NODE`.
Closing the middle arc sends the proposal around the next aisle.
Closing the lift blocks the task. A wrong level, a pose older than
2 seconds, an unknown closure, a changed revision or inadequate clearance
also blocks the proposal.

## Frames, reservations and limits

In [REP-105](https://www.ros.org/reps/rep-0105.html) terms, a surveyed
transform would locate `warehouse` relative to the global `map` frame.
Here `warehouse-map/1` is a fixed 90° rotation plus (120, 20) m.
The inverse is (map_y − 20, 120 − map_x). Keep the floor separately.
Localization supplies `map → odom`, while the local odometry system
supplies `odom → base_link`. This example takes the composed robot
position in `map` and checks it is within 5 cm of the starting waypoint.
It refuses raw odometry. No localization or transform estimation occurs.

The [notebook](../notebooks/12-a-robots-building.qmd) compares two robots
swapping ends over the same five seconds with dispatch at 17 seconds.
An uncertainty interval of ±0.5 s makes a one-second nominal gap insufficient
under a closed-interval rule. A valid later slot assumes off-lane staging
and an empty exit. The reservation check models circular bodies on single
straight legs. It does not prove an entire route safe. The navigation and
safety systems retain obstacle detection, live reservations, localization,
lift interlocks, braking, emergency stop and real-time deadlines.
