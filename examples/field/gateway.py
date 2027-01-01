"""Exercise the fixed local gateway protocol on Linux. Use a trusted build."""

import argparse
import csv
import json
import os
import platform
import resource
import shutil
import subprocess
import sys
import tempfile
from hashlib import sha256
from pathlib import Path
from time import perf_counter_ns

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tests/release"))
from rehearse import fixture, require  # noqa: E402

PACKS = ROOT / "examples/field/packs"


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def check_commands(work, build, env):
    checks = {}
    for manifest in sorted((ROOT / "extensions").glob("*/package/extension.json")):
        name = manifest.parents[1].name
        place = work / "relate/extensions" / name
        place.mkdir(parents=True)
        exe = build / name
        require(os.access(exe, os.X_OK), f"not executable: {name}")
        shutil.copy2(manifest, place / manifest.name)
        shutil.copy2(exe, place / name)
        subprocess.run(
            ["relate", "extension", "check", place], env=env, check=True, stdout=sys.stderr
        )
        folder = work / name
        folder.mkdir()
        test = fixture(name, folder, env)
        require(
            test["host"] == "1.7.0"
            and test["tool"] == json.loads(manifest.read_bytes())["version"],
            "unexpected runtime",
        )
        checks[name] = {"tool": test["tool"], "total": test["total"], "sha256": digest(exe)}
    require(len(checks) == 11, "expected all eleven commands")
    return checks


def prepare(work, env):
    src = PACKS / "warehouse1.json"
    require(
        digest(src) == json.loads((PACKS / "sha256.json").read_bytes())[src.name], "untrusted pack"
    )
    pack = json.loads(src.read_bytes())

    def cli(*args):
        return subprocess.check_output(
            ["relate", *args, "-d", work / "db"], env=env, cwd=work, timeout=30
        )

    def rows(statement):
        return [
            json.loads(line)
            for line in cli("query", "--read-only", "--mode", "jsonl", statement).splitlines()
        ]

    cli("query", (ROOT / "examples/routing/network.cypher").read_text())
    for label in ("Section", "Building"):
        path = work / f"{label}.csv"
        with path.open("w", newline="") as f:
            csv.writer(f).writerows([("id", "name", "wkt"), *pack["layers"][label]])
        cli("run", "geo-import", path, "--label", label, "--key", "id", "--frame", "Lab")
    cli(
        "run",
        "geo-enrich",
        "--from",
        "Section",
        "--to",
        "Building",
        "--type",
        "INSPECT",
        "--predicate",
        "intersects",
    )
    visits = [
        r["id"]
        for r in rows(
            "MATCH (:Section)-[:INSPECT]->(b:Building) RETURN DISTINCT b.key AS id ORDER BY id"
        )
    ]
    nodes = [
        [r["id"], r["x"], r["y"]]
        for r in rows(
            "MATCH (j:Junction) WHERE j.key IN ['a','b','c'] RETURN j.key AS id,j.loc.x AS x,j.loc.y AS y ORDER BY id"
        )
    ]
    roads = [
        [r["id"], r["a"], r["b"], r["m"]]
        for r in rows(
            "MATCH (a:Junction)-[s:SEGMENT]->(b:Junction) WHERE a.key IN ['a','b','c'] AND s.car=true RETURN s.key AS id,a.key AS a,b.key AS b,s.lengthM AS m ORDER BY id"
        )
    ]
    require(
        visits == pack["expected"]["visits"]
        and sorted(pack["roads"]) == roads
        and nodes == [["a", 0, 0], ["b", 1000, 0], ["c", 500, 500]],
        "different graph",
    )
    snapshot = work / "snapshot.json"
    snapshot.write_bytes(
        (json.dumps(dict(visits=visits, nodes=nodes, roads=roads), sort_keys=True) + "\n").encode()
    )
    snapshot.chmod(0o400)
    start = perf_counter_ns()
    answer = json.loads(
        cli(
            "run",
            "geo-route",
            "--mode",
            "waypoints",
            "--profile",
            "drive",
            "--request",
            '{"stops":["a","b"]}',
            "--json",
        )
    )
    require(answer["details"]["result"]["lengthM"] == 1000, "wrong route")
    return snapshot, (perf_counter_ns() - start) // 1000


def rss(pid):
    status = Path(f"/proc/{pid}/status").read_text()
    return int(next(s for s in status.splitlines() if s.startswith("VmRSS:")).split()[1])


def replay(exe, path, pin, rounds):
    expected = [{"edges": ["road/0/f"], "m": 1000}, {"edges": ["up", "down"], "m": 1600}, None]
    timings = []
    for i in range(rounds):
        start = perf_counter_ns()
        header = path.read_bytes()
        require(sha256(header).hexdigest() == pin, "replace damaged snapshot")
        with subprocess.Popen([exe], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
            try:
                child.stdin.write(header)
                child.stdin.flush()
                require(
                    json.loads(child.stdout.readline()) == {"visits": ["long", "shared"]},
                    "inspection mismatch",
                )
                cold = (perf_counter_ns() - start) // 1000
                warm = []
                for _ in range(10):
                    start = perf_counter_ns()
                    child.stdin.write(b"DBR")
                    child.stdin.flush()
                    require(
                        [json.loads(child.stdout.readline()) for _ in expected] == expected,
                        "route mismatch",
                    )
                    warm.append((perf_counter_ns() - start) // 1000)
                resident = rss(os.getpid()) + rss(child.pid)
                if i % 2 == 0:
                    child.kill()
                else:
                    child.stdin.close()
                    require(child.wait(timeout=10) == 0, "shutdown")
                timings.append(
                    {"open_us": cold, "three_routes_us": warm, "warmCombinedKiB": resident}
                )
            finally:
                if child.poll() is None:
                    child.kill()
    require(digest(path) == pin, "snapshot modified")
    return timings


def run(work, build, rounds):
    require(platform.system() == "Linux" and 2 <= rounds <= 500, "Linux, 2 to 500 rounds")
    dist = platform.freedesktop_os_release()
    env = dict(os.environ, XDG_CONFIG_HOME=str(work), DO_NOT_TRACK="1")
    commands = check_commands(work, build, env)
    path, cli = prepare(work, env)
    pin = digest(path)
    exe = build / "examples/field_gateway"
    tests = replay(exe, path, pin, rounds)
    try:
        replay(exe, path, "0" * 64, 1)
    except ValueError:
        pass
    else:
        raise AssertionError("accepted damaged revision")
    return dict(
        arch=platform.machine(),
        os=dist["PRETTY_NAME"],
        kernel=platform.release(),
        libc=platform.libc_ver(),
        host=digest(Path(shutil.which("relate"))),
        commands=commands,
        worker=digest(exe),
        snapshot=pin,
        volume=subprocess.check_output(["stat", "-f", "-c", "%T", work], text=True).strip(),
        freeBytes=shutil.disk_usage(work).free,
        cli_us=cli,
        largestChildKiB=resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss,
        launches=tests,
    )


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("build", type=Path, help="target/release or target/debug")
    ap.add_argument("--rounds", type=int, default=20)
    args = ap.parse_args()
    with tempfile.TemporaryDirectory() as d:
        print(json.dumps(run(Path(d), args.build.resolve(), args.rounds), indent=2))
