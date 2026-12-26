"""Publication guard for the executed, public-data-only training pages."""
from pathlib import Path
import re

from bs4 import BeautifulSoup

ROOT = Path(__file__).resolve().parents[1] / "examples/site/_site/notebooks"


def screen(text):
    # Check output, never echo suspect values in the log.
    if re.search(r"(?i)sk-ant-|gh[pousr]_[a-z0-9]{20}|github_pat_|bearer\s+\S+|"
                 r"api[_-]?key\s*[:=]|LIVE HOSTED RESPONSE|Hosted trial stopped|"
                 r"home address|private[_ ](?:site|location)|device[_ ]id|/home/[^/]+/", text):
        raise ValueError("Reject potentially private or hosted training output")
    # Only the two public walking origins may be printed as coordinate pairs.
    for raw_x, raw_y in re.findall(r"[\[(](-?\d+\.\d{4,}),\s*(-?\d+\.\d{4,})[])]", text):
        x, y = float(raw_x), float(raw_y)
        if not any(abs(x-lon) < 0.0001 and abs(y-lat) < 0.0001
                   for lon, lat in [(-122.6794, 45.5189), (-122.6813, 45.5231)]):
            raise ValueError("Unexpected coordinate in training output")


def verify():
    for invalid in ("Authorization: Bearer fixture", "private_location", "[-122.12345, 45.54321]",
                    "LIVE HOSTED RESPONSE", "sk-ant-" + "fixture"):
        try:
            screen(invalid)
        except ValueError:
            continue
        raise AssertionError("Canary escaped publication checks")
    for n, required in [
        ("15", ["Optional sentence vectors · unrun", "recall@2", "Area → rank"]),
        ("18", ["Hosted trial unrun", "Illustrative answer", "GTFS import", "read-only lookup"]),
    ]:
        page, = ROOT.glob(n + "-*.html")
        doc = BeautifulSoup(page.read_text(), "html.parser")
        rendered = "\n".join(cell.get_text(" ", strip=True) for cell in doc.select(".cell-output"))
        assert all(item in rendered for item in required), "Missing offline example"
        screen(rendered)
    print("Verified offline search and agent outputs and privacy canaries")


if __name__ == "__main__":
    verify()
