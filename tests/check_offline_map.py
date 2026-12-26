"""Execute notebook 04 with external connections and DNS forbidden."""
from pathlib import Path
import os
import runpy
import sys
from tempfile import TemporaryDirectory

root = Path(__file__).resolve().parents[1]
notebook, = (root / "examples/notebooks").glob("04-*.qmd")
run = runpy.run_path(str(root / "examples/tools/run_notebook.py"))["run"]
attempts = []


def offline(event, args):
    if event in {"socket.connect", "socket.getaddrinfo", "socket.gethostbyname", "socket.sendto"}:
        attempts.append(event)
        raise AssertionError("Offline example tried to access the network")


with TemporaryDirectory() as folder:
    target = Path(folder) / "map.png"
    os.environ.update(SPATIAL_MAP_PNG=str(target), SPATIAL_ONLINE_MAP="0", MPLBACKEND="Agg")
    os.chdir(root / "examples/site")
    sys.addaudithook(offline)
    assert run(notebook)
    assert target.stat().st_size > 10000 and b"TriMet" in target.read_bytes()
    assert not attempts, attempts
    print("Offline map verified with zero connection or DNS attempts")
