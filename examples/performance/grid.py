"""Reproducible Cartesian control, dimensions in metres, no external data."""
from hashlib import sha256
import json
from math import hypot
from pathlib import Path


def coordinates(key, edited):
    row, column = divmod(key, 100)
    return 10 * column + (6 if edited and column == 9 else 0), 10 * row


def plan(folder, size):
    assert 100 <= size <= 1_000_000 and size % 100 == 0
    probes = [str(i * 83 % size) for i in range(55)]
    rows = size // 100
    inputs = {}
    for file, edited in [("sites", False), ("edits", True), ("replacement", True)]:
        path = folder / (file + ".csv")
        with path.open("w") as f:
            f.write("id,x,y\n")
            for key in (range(9, size, 100) if file == "edits" else range(size)):
                x, y = coordinates(key, edited)
                f.write(f"{key},{x},{y}\n")
        inputs[file] = sha256(path.read_bytes()).hexdigest()
    with (folder / "yards.csv").open("w") as f:
        f.write("id,wkt\n")
        for i in range(10):
            a, b, h = 100 * i - 5, 100 * i + 95, 10 * rows - 5
            f.write(f'Y{i},"POLYGON(({a} -5,{b} -5,{b} {h},{a} {h},{a} -5))"\n')
    inputs["yards"] = sha256((folder / "yards.csv").read_bytes()).hexdigest()

    def neighbours(key, edited):
        x, y = coordinates(key, edited)
        result = []
        for offset in (-101, -100, -99, -1, 1, 99, 100, 101):
            dest = key + offset
            if not 0 <= dest < size:
                continue
            u, v = coordinates(dest, edited)
            distance = hypot(u-x, v-y)
            if distance <= 11:
                result.append(dict(k=str(dest), d=distance, z=f"Y{(u+5)//100}"))
        return sorted(result, key=lambda row: row["k"])

    # After a 6 m move, 8→9 disappears, 9→10 is now 4 m. A diagonal
    # from the moved column to column 10 is sqrt(116) and enters range.
    def expected(edited):
        pairs = 2 * size - rows - 100
        if edited:
            pairs += 2 * (rows - 1) - rows
        answers = {}
        for origin in sorted(set(probes + ["8", "9", "10", "109", str(size-1)])):
            if int(origin) < size:
                answers[origin] = neighbours(int(origin), edited)
        return dict(pairs=pairs, answers=answers)

    meta = dict(size=size, probes=probes, inputs=inputs,
                checks={"base": expected(False), "edited": expected(True)})
    (folder / "plan.json").write_text(json.dumps(meta))
    return meta


if __name__ == "__main__":
    import sys
    plan(Path(sys.argv[1]), int(sys.argv[2]))
