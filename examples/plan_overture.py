"""Plan and run a local Overture import against a temporary Relate store."""

import json
import os
from pathlib import Path
import subprocess
import tempfile


def main():
    source = Path(__file__).resolve().parents[1] / "fixtures/overture/transportation"
    with tempfile.TemporaryDirectory() as directory:
        command = [
            os.environ.get("RELATE_BIN", "relate"),
            "run", "overture-to-graph", str(source),
            "--theme", "transportation",
            "--bbox", "-122.6805,45.5185,-122.6775,45.5195",
            "--json", "-d", str(Path(directory) / "demo"),
        ]
        preview = json.loads(subprocess.check_output([*command, "--plan"]))
        assert not preview["recorded"]
        plan = preview["details"]["plan"]
        print("Projected bytes", plan["projectedBytes"])
        print("Candidate source rows", plan["rowUpperBound"])
        # Graph rows include generated arcs. Choose an independent limit.
        actual = json.loads(subprocess.check_output([
            *command,
            "--max-transfer-bytes", str(plan["uploadBytes"]),
            "--max-decoded-bytes", "1048576",
            "--max-features", "100",
        ]))
        report = actual["details"]["execution"]
        print("Input bytes", report["uploadBytes"])
        print("Network bytes", report["networkBytes"])
        print("Connectors loaded", actual["details"]["connectorsLoaded"])
        print("Committed graph rows", actual["rowsSent"])


if __name__ == "__main__":
    main()
