"""Install the MCP wheel into a clean environment and list its tools without a checkout."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import venv


def main(wheel):
    wheel = Path(wheel).resolve()
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        venv.create(root / "venv", with_pip=True)
        subprocess.run([root / "venv/bin/pip", "install", "--quiet", "--no-index", wheel], check=True)
        lines = [
            {"id": 1, "method": "initialize", "params": {}},
            {"method": "notifications/initialized"},
            {"id": 2, "method": "tools/list"},
        ]
        output = subprocess.check_output(
            [root / "venv/bin/spatially-relate-mcp", "--database", root / "store"], cwd=root, text=True,
            input="".join(json.dumps({"jsonrpc": "2.0", **line}) + "\n" for line in lines), timeout=60)
    first, second = map(json.loads, output.splitlines())
    version = first["result"]["serverInfo"]["version"]
    assert wheel.name.split("-")[1] == version, (wheel.name, version)
    tools = {tool["name"] for tool in second["result"]["tools"]}
    assert tools == {"geo-analyze", "geo-route", "geo-describe", "geo-enrich"}, tools
    print(f"spatially-relate-mcp {version} starts from its wheel with {len(tools)} read-only tools")


if __name__ == "__main__":
    main(sys.argv[1])
