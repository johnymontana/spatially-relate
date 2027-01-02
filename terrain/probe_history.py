"""Opt-in network example. No files are written."""

import argparse

from . import history


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--live", action="store_true", required=True)
    parser.add_argument("source", choices=["fpa", "mtbs"])
    args = parser.parse_args()
    bounds = [680000, 5130000, 690000, 5140000]
    if args.source == "fpa":
        capture = history.capture_fpa(bounds, 26911)
        print("Reports", len(history.occurrences(capture, bounds, 26911)), capture["featuresSHA256"])
    else:
        grid = bounds, 26911, 2021, 250
        receipt, raw = history.capture_mtbs(*grid)
        result = history.severity(receipt, raw, *grid)
        print("Mapped", len(result["cells"]), "masked", result["masked"], "unknown", result["unmapped"],
              receipt["sha256"])


if __name__ == "__main__":
    main()
