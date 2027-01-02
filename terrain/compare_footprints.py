"""Run JS and GEOS on the shared contract plus reproducible oblique sweeps."""
import json
from pathlib import Path
import random
import subprocess

from .footprints import FootprintIndex

HERE = Path(__file__).parent
RUN = """
import {readFileSync} from 'node:fs';
import {footprintIndex} from './browser/footprints.js';
const {layer, requests}=JSON.parse(readFileSync(0));
const index=footprintIndex(layer);
console.log(JSON.stringify(requests.map(q=>index.query(q))));
"""


def compare():
    fixture = json.loads((HERE / "footprints.json").read_text())
    layer = fixture["layer"]
    rng = random.Random(5407)

    def point():
        return [rng.uniform(20, 730), rng.uniform(20, 380)]

    requests = [dict(case[1], frame=layer["frame"]) for case in fixture["cases"] if len(case) == 4]
    for _ in range(512):
        requests.append(dict(frame=layer["frame"], start=point(), end=point(),
                             radiusM=rng.uniform(0, 24), uncertaintyM=rng.uniform(0, 9),
                             driftM=rng.uniform(0, 19), bufferM=rng.uniform(0, 15)))

    browser = json.loads(subprocess.check_output(
        ["node", "--input-type=module", "-e", RUN], cwd=HERE.parent,
        input=json.dumps(dict(layer=layer, requests=requests)).encode()))
    native = FootprintIndex(layer)
    maximum = 0
    for request, result in zip(requests, browser, strict=True):
        expected = native.query(request)
        # Drawing rings may begin at different vertices.
        for row in (expected, result):
            row.pop("ring")
        for left, right in zip(expected["hits"], result["hits"], strict=True):
            maximum = max(maximum, abs(left.pop("distanceM") - right.pop("distanceM")))
        if expected != result or maximum > 1e-6:
            raise AssertionError((request, expected, result, maximum))
    print(f"{len(requests)} sweeps, maximum difference {maximum:.3g} m")


if __name__ == "__main__":
    compare()
