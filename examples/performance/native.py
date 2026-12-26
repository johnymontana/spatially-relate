"""Resource-bounded synthetic Relate host, routing and GTFS controls."""
import argparse
import csv
from io import StringIO
from time import perf_counter_ns
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
from zipfile import ZipFile, ZipInfo

from grid import plan
from run import HERE, metadata, monitor


def stamp(offset):
    seconds = offset + 8 * 3600
    return f"{seconds//3600:02}:{seconds//60%60:02}:{seconds%60:02}"


def timetable(path, n):
    trips = ["route_id,service_id,trip_id"]
    calls = ["trip_id,arrival_time,departure_time,stop_id,stop_sequence"]
    for t in range(n // 2):
        trips.append(f"Blue,Daily,T{t}")
        for stop, seq, at in [("A", 1, stamp(t)), ("B", 2, stamp(t+120))]:
            calls.append(f"T{t},{at},{at},{stop},{seq}")
    sources = {
        "agency": "agency_id,agency_name,agency_url,agency_timezone\nX,Example,https://example.org,UTC",
        "routes": "route_id,agency_id,route_short_name,route_long_name,route_type\nBlue,X,1,Shuttle,3",
        "stops": "stop_id,stop_name,stop_lat,stop_lon\nA,Start,45,-122.02\nB,End,45,-122",
        "trips": "\n".join(trips),
        "stop_times": "\n".join(calls),
        "calendar_dates": "service_id,date,exception_type\nDaily,20270112,1",
    }
    with ZipFile(path, "w") as archive:
        for name, body in sources.items():
            archive.writestr(ZipInfo(name+".txt"), body+"\n")


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def install(root, binaries):
    os.environ.update(XDG_CONFIG_HOME=str(root / "xdg"), RELATE_AGENT_MODE="0", RELATE_MAX_ROWS="0")
    version = subprocess.check_output(["relate", "--version"], text=True).splitlines()[0]
    if "1.7.0" not in version:
        raise RuntimeError(version)
    subprocess.run(["relate", "telemetry", "off"], check=True, capture_output=True)
    hashes = {}
    for tool in ("geo-route", "gtfs-to-graph", "geo-import", "geo-enrich"):
        stage = root / tool
        stage.mkdir()
        for path in [binaries / tool, HERE.parents[1] / "extensions" / tool / "package/extension.json"]:
            shutil.copy2(path,stage)
            hashes[tool + "/" + path.name] = digest(path)
        subprocess.run(["relate", "extension", "install", tool, "--from", str(stage)],
                       check=True, stdout=subprocess.DEVNULL)
    return dict(host=version, artifacts=hashes)


def trial(root, workload, n, limits):
    phases = {}
    db = root / "db"
    result = dict(size=n, workload=workload, phases=phases, state="verified")

    def cli(phase, *args):
        record = monitor(["relate", *map(str,args), "-d", str(db)], root, limits)
        phases[phase] = record
        text = (root/"log").read_text()
        if record["stop"]:
            raise TimeoutError(record["stop"])
        if record["exit"]:
            raise RuntimeError(text[-500:])
        return [json.loads(line) for line in text.splitlines() if line.startswith("{")]

    def query(phase, statement):
        return cli(phase,"query","--mode","jsonl",statement)

    def run(phase, tool, *args):
        report, = cli(phase, "run", tool, *args, "--json")
        assert report["status"] == ("dry-run" if "--dry-run" in args else "complete"), report["message"]
        assert report["skipped"] == 0
        phases[phase].update({k:report["details"][k] for k in (
            "loadMs","pairs","paths","arcs","junctions","unit","search","candidates","refinements"
        ) if k in report["details"]})
        return report

    try:
        if workload == "polygon":
            data = plan(root, n)
            result.update(checksums=data["inputs"], vertices=n+50, pairs=n, overlaps=0,
                          inputBytes=sum((root/name).stat().st_size for name in ("sites.csv","yards.csv")))
            source = root / "sites.csv"
            # First access via this consumer. The generator has already touched
            # the filesystem cache. No network or kernel cold-start inference.
            timings = {}
            for mode in ("first", "cached"):
                t = perf_counter_ns()
                if mode == "first":
                    cached = source.read_bytes()
                raw = memoryview(cached)
                timings[mode+"ReadMs"] = (perf_counter_ns()-t)/1e6
                t = perf_counter_ns()
                rows = list(csv.DictReader(StringIO(str(raw, "utf-8"))))
                timings[mode+"DecodeMs"] = (perf_counter_ns()-t)/1e6
                assert len(rows) == n and [int(r["id"]) for r in rows] == list(range(n))
                del rows
            result["inputMs"] = timings
            for label, name in (("Site", "sites.csv"), ("Yard", "yards.csv")):
                run("import"+label,"geo-import",root/name,"--label",label,"--key","id","--frame","Grid")
            opts = ("geo-enrich","--from","Site","--to","Yard","--predicate","within")
            preview = run("preview",*opts,"--dry-run")
            assert preview["details"]["pairs"] == n and not preview["recorded"]
            search = preview["details"]["search"]
            assert search["candidates"] >= search["refinements"] >= n
            run("join",*opts)
            rows = query("reopen","MATCH (s:Site)-[:WITHIN]->(y:Yard) RETURN s.key AS s,y.key AS y")
            assert len(rows) == n
            assert {r["s"]:r["y"] for r in rows} == {str(i):"Y"+str(i%100//10) for i in range(n)}
            result["outputBytes"] = (root/"log").stat().st_size
        elif workload == "network":
            seed = (f"CREATE (:Frame {{key:'Floor',unit:'m'}}) WITH 1 AS a UNWIND range(0,{n-1}) AS i "
                    "CREATE (:Waypoint {key:toString(i),frame:'Floor',loc:point({x:i*10.0,y:0.0})})")
            edges = (f"UNWIND range(0,{n-2}) AS i MATCH (a:Waypoint {{key:toString(i)}}),"
                     "(b:Waypoint {key:toString(i+1)}) CREATE (a)-[:LANE "
                     "{key:toString(i),lengthM:10.0,foot:true}]->(b)")
            result.update(sha256=sha256((seed+edges).encode()).hexdigest(),vertices=n,arcs=n-1)
            query("create", seed)
            query("index", "CREATE INDEX waypoints FOR (p:Waypoint) ON (p.key)")
            query("wire", edges)
            for count in [1, 20]:
                file = root / "pairs.csv"
                file.write_text("fromKey,toKey\n"+"".join(f"{i},{n-1-i}\n" for i in range(count)))
                report = run(f"route{count}", "geo-route", "--node-label","Waypoint","--edge-type","LANE",
                             "--mode","pairs","--pairs",file,"--weight","distance")
                assert report["details"]["paths"] == count
                answers = query(f"reopen{count}", "MATCH (p:RoutePath) RETURN p.originKey AS a,"
                                "p.destKey AS b,p.lengthM AS length,p.unit AS unit")
                assert len(answers) == count
                assert {r["a"]:(r["b"],r["length"],r["unit"]) for r in answers} == {
                    str(i):(str(n-1-i),10*(n-1-2*i),"m") for i in range(count)}
        elif workload == "timetable":
            path = root / "shuttle.zip"
            timetable(path, n)
            result.update(sha256=digest(path),inputBytes=path.stat().st_size,trips=n//2,calls=n)
            run("import", "gtfs-to-graph", path, "--date","20270112","--time-expanded","--transfer-m","0")
            assert query("reopen", "MATCH (c:StopTime) RETURN count(c) AS n") == [{"n":n}]
            run("transit", "geo-route", "--mode","transit","--from-stop","A","--to-stop","B","--depart","07:59")
            assert query("verify", "MATCH (p:RoutePath) RETURN p.originKey AS a,p.destKey AS b,"
                         "p.costS AS cost,p.arriveS AS arrival") == [dict(a="A",b="B",cost=180,arrival=28920)]
        else:
            # Coincident points are all eligible. The upper bound is exact.
            path = root / "cluster.csv"
            path.write_text("id,x,y\n"+"".join(f"{i},0,0\n" for i in range(n)))
            result.update(inputBytes=path.stat().st_size,sha256=digest(path),vertices=n,pairs=n*(n-1)//2)
            run("import","geo-import",path,"--label","Site","--key","id","--frame","Local")
            options = ("geo-enrich","--from","Site","--predicate","dwithin","--distance-m","11")
            preview = run("preview",*options,"--dry-run")
            assert preview["details"]["pairs"] == result["pairs"] and not preview["recorded"]
            run("join",*options)
            assert query("reopen","MATCH (:Site)-[:NEAR]->(:Site) RETURN count(*) AS n") == [{"n":result["pairs"]}]
        result["diskBytes"] = sum(p.stat().st_size for p in db.rglob("*") if p.is_file())
    except TimeoutError as exc:
        result.update(state="stopped",reason=str(exc))
    except Exception as exc:
        result.update(state="failed",reason=type(exc).__name__)
        print(workload, n, phases.keys(), exc)
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("binaries", type=Path)
    parser.add_argument("--trials", type=int, default=3)
    parser.add_argument("--seconds", type=int, default=120)
    parser.add_argument("--rss", type=int, default=1024)
    parser.add_argument("--ceiling", type=int, default=10000)
    args = parser.parse_args()
    if min(args.seconds,args.rss) <= 0 or not 1 <= args.trials <= 100 or not 1 <= args.ceiling <= 100000:
        parser.error("use 1–100 trials with a ceiling of up to 100000")
    failed = False
    with TemporaryDirectory() as tmp, args.output.open("x") as out:
        info = metadata()
        info.update(install(Path(tmp), args.binaries),revision="host-v2", release="spatial 0.4.0",
                    profile=args.binaries.name, command=["python","native.py", *info["command"][2:]])
        info["locks"].update({p.name:digest(p) for p in (Path(__file__),HERE.parents[1]/"Cargo.lock")})
        print(json.dumps(dict(metadata=info,rssMiB=args.rss,seconds=args.seconds,ceiling=args.ceiling)),file=out)
        for i in range(args.trials):
            for case in ["polygon","network","timetable","dense"]:
                for size in ([100,400,1000,10000] if case == "dense" else [1000,10000,100000,1000000]):
                    if size > args.ceiling or (case == "dense" and size*(size-1)//2 > 100000):
                        row = dict(workload=case,size=size,state="skipped",reason="row or 100k pair ceiling")
                    else:
                        with TemporaryDirectory(dir=tmp) as work:
                            row = trial(Path(work),case,size,args)
                        print(i, case, size, row["state"], flush=True)
                    print(json.dumps(dict(row,trial=i),separators=(",",":")),file=out,flush=True)
                    failed |= row["state"] == "failed"
    if failed:
        raise SystemExit(1)
