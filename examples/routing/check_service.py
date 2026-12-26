"""Verify two real GTFS imports made from a synthetic exception calendar."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import subprocess

from replace_day import fixture

HERE = Path(__file__).parent


def check(folder):
    feed = folder / "feed.zip"
    fixture(feed, True)
    for date, trip, arrival in [("20270111", "Express", 30060), ("20270112", "Local", 30360)]:
        db = folder / date

        def call(*args):
            return subprocess.check_output(["relate", *args, "-d", db], text=True)

        report = json.loads(call("run", "gtfs-to-graph", feed, "--time-expanded", "--date", date, "--json"))
        assert not report["skipped"] and report["status"] == "complete"
        call("query", (HERE / "access.cypher").read_text())
        call("query", "CREATE (:ServiceDay {key:'" + date + "',agency:'X',revision:'fixture-1',"
                      "timezone:'Etc/UTC',coverage:'complete'})")
        request = json.loads((HERE / "overnight.json").read_text())
        request["transit"].update(serviceDate=date, depart="07:58:00")
        response = json.loads(call("run", "geo-route", "--mode", "access", "--json",
                                   "--request", json.dumps(request)))
        answer = response["details"]["result"]
        # Ready at 07:59, then one minute waiting, eight minutes inbound.
        # Walk three minutes from B to C. The exception removes Express.
        assert [leg["tripKey"] for leg in answer["legs"] if leg["kind"] == "ride"] == ["In", trip]
        assert answer["arriveS"] == arrival
        assert answer["seconds"] == sum(leg["seconds"] for leg in answer["legs"])
        assert answer["service"]["serviceDate"] == date
        assert not response["recorded"]
        print(date, trip, answer["legs"][-1]["arrive"])


if __name__ == "__main__":
    with TemporaryDirectory() as tmp:
        check(Path(tmp))
