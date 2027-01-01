"""Stamp, write, suppress, check and the command line."""

import json
import os
import shutil
import subprocess
import sys

import numpy as np
import pyarrow as pa
import pyarrow.parquet as pq
import pyogrio
import pytest
import shapely

from parcels import schema
from parcels.pipeline import geometry as geo
from parcels.pipeline import stamp as stamping
from parcels.pipeline.check import check
from parcels.pipeline.conform import conform
from parcels.pipeline.fetch import Client
from parcels.pipeline.run import run
from parcels.pipeline.stamp import Table, stamp
from parcels.pipeline.suppress import suppress
from parcels.pipeline.work import PipelineError, Work, read_json
from parcels.pipeline.write import write
from parcels.schema.check import check_file
from parcels.tests.pipeline import (
    BLOCKS,
    EXPECTED,
    FIXTURES,
    RECORD,
    ROOT,
    lot,
    source,
    table,
    tree,
)


@pytest.fixture(scope="module")
def finished(tmp_path_factory):
    """The fixture source through every stage. Tests copy it before they change it."""
    work = Work(tmp_path_factory.mktemp("run") / "work", memory="1GB")
    assert run(RECORD, work, blocks=BLOCKS).detail["ok"]
    return work


@pytest.fixture
def copy(finished, tmp_path):
    shutil.copytree(finished.root, tmp_path / "copy")
    return Work(tmp_path / "copy", memory="1GB")


# --- stamp -----------------------------------------------------------------------------------


def test_the_kinds_are_those_of_areas_json():
    for country, (_, prefixes) in stamping.BLOCKS.items():
        kinds = {a["kind"]: a for a in schema.areas(country)}
        # One kind needs the address points inside a parcel, which stamp does not read.
        derived = {*prefixes, *stamping.ASSIGNED[country], *stamping.LAYERS[country]}
        assert kinds.keys() - derived == ({"postcode_district"} if country == "gb" else set())
        for kind, length in prefixes.items():
            assert len(kinds[kind]["example"]) == length


def test_stamp_gives_prefixes_and_counts_what_lies_outside(finished):
    counts = read_json(finished.path("reports/stamp.json"))["counts"]
    assert counts == {"parcels": 12, "outsideEveryBlock": EXPECTED["raw"]["outsideEveryBlock"]}
    rows = tree(finished, "normalised")
    outside = rows["us/99005/05-0302"]
    assert all(v is None for k, v in outside.items() if k.startswith("area_"))
    inside = rows["us/99005/05-0101"]
    assert inside["area_block"] == "990050001001000"
    assert [inside[f"area_{k}"] for k in ("state", "county", "tract", "block_group", "zcta")] == [
        "99",
        "99005",
        "99005000100",
        "990050001001",
        None,
    ]


def test_an_edge_belongs_to_the_smallest_code_and_tables_give_the_rest(work, tmp_path):
    point = shapely.Point(-87.5, 43.2)
    path = source(tmp_path, [({"ID": "1"}, point), ({"ID": "2"}, lot(3))])
    conform(path, work)
    shapes = [shapely.box(-87.5, 43.1, -87.4, 43.3), shapely.box(-87.6, 43.1, -87.5, 43.3)]
    pyogrio.raw.write(
        tmp_path / "blocks.gpkg",
        geometry=shapely.to_wkb(np.array(shapes)),
        field_data=[np.array(["990010001001002", "990010001001001"], object)],
        fields=np.array(["CODE"], object),
        layer="b",
        driver="GPKG",
        geometry_type="Polygon",
        crs="EPSG:4326",
    )
    (tmp_path / "place.txt").write_text(
        "BLOCKID|PLACEFP\n990010001001001|12345\n990010001001002|\n"
    )
    (tmp_path / "zcta.csv").write_text("z,b\n99991,990010001001002\n")
    assign = {
        "place": Table(tmp_path / "place.txt", "BLOCKID", "PLACEFP"),
        "zcta": Table(tmp_path / "zcta.csv", "b", "z"),
    }
    counts = stamp(path, work, tmp_path / "blocks.gpkg", block_field="CODE", assign=assign).counts
    write(path, work)
    got = {
        k[-1]: (r["area_block"][-1], r["area_place"], r["area_zcta"])
        for k, r in tree(work, "normalised").items()
    }
    assert got == {"1": ("1", "9912345", None), "2": ("2", None, "99991")}
    assert (counts["without_place"], counts["without_zcta"]) == (1, 1)
    with pytest.raises(PipelineError, match="no table gives csd"):
        stamp(path, work, tmp_path / "blocks.gpkg", assign={"csd": assign["zcta"]})
    with pytest.raises(PipelineError, match="no field GEOID20"):
        stamp(path, work, tmp_path / "blocks.gpkg")
    (tmp_path / "latin.csv").write_bytes(b"b,z\n990010001001002,\xe9\n")
    for wrong in (
        Table(tmp_path / "zcta.csv", "nope", "z"),
        Table(tmp_path / "latin.csv", "b", "z"),
    ):
        with pytest.raises(PipelineError, match="zcta: .* is not a UTF-8 table with the columns"):
            stamp(
                path,
                work,
                tmp_path / "blocks.gpkg",
                block_field="CODE",
                assign={"zcta": wrong},
            )


def test_a_layer_that_blocks_do_not_nest_in_has_its_own_test(work, tmp_path):
    path = source(tmp_path, [({"ID": "1"}, lot(0))])
    data = json.loads(path.read_text())
    data["id"], data["coverage"] = (
        "ca-zz-test",
        {"country": "ca", "region": "zz", "jurisdiction": "9901001"},
    )
    path.write_text(json.dumps(data))
    conform(path, work)
    for name, field, code in (("db", "DBUID", "99010001001"), ("fsa", "CFSAUID", "X9X")):
        pyogrio.raw.write(
            tmp_path / f"{name}.gpkg",
            geometry=shapely.to_wkb(np.array([lot(-1, -1, 1.0)])),
            field_data=[np.array([code], object)],
            fields=np.array([field], object),
            layer=name,
            driver="GPKG",
            geometry_type="Polygon",
            crs="EPSG:4326",
        )
    stamp(
        path,
        work,
        tmp_path / "db.gpkg",
        layers={"fsa": Table(tmp_path / "fsa.gpkg", None, "CFSAUID")},
    )
    write(path, work)
    (row,) = tree(work, "normalised").values()
    assert [row[f"area_{k}"] for k in ("province", "cd", "da", "db", "fsa", "csd")] == [
        "99",
        "9901",
        "99010001",
        "99010001001",
        "X9X",
        None,
    ]
    assert check(work).counts["problems"] == 0


# --- write -----------------------------------------------------------------------------------


def test_write_keeps_the_order_row_groups_and_metadata(work, tmp_path):
    n = schema.MAX_ROW_GROUP_ROWS + 500
    rng = np.random.default_rng(1)
    xy = rng.uniform((-87.5, 43.0), (-87.0, 43.5), (n, 2)).round(7)
    xy[1::50] = xy[::50][: len(xy[1::50])]
    path = source(tmp_path, [({"ID": str(i)}, p) for i, p in enumerate(shapely.points(xy))])
    conform(path, work, retrieved="2027-01-15")
    write(path, work)
    (file,) = work.path("normalised").rglob("*.parquet")
    assert file.relative_to(work.path("normalised")).as_posix() == (
        "country=us/region=zz/jurisdiction=99001/part-0.parquet"
    )
    parquet = pq.ParquetFile(file)
    groups = [parquet.metadata.row_group(i) for i in range(parquet.metadata.num_row_groups)]
    assert [g.num_rows for g in groups] == [schema.MAX_ROW_GROUP_ROWS, 500]
    assert {g.column(i).compression for g in groups for i in range(g.num_columns)} == {"ZSTD"}
    metadata = {k.decode(): v.decode() for k, v in parquet.metadata.metadata.items()}
    assert (metadata["parcels:schema"], metadata["parcels:profile"]) == (schema.version(), "public")
    assert json.loads(metadata["parcels:sources"]) == [
        {
            "id": "us-zz-test",
            "license_class": "open",
            "license_url": "https://example.org/licence",
            "attribution": None,
            "retrieved": "2027-01-15",
            "roll_year": None,
        }
    ]
    assert json.loads(metadata["geo"])["columns"]["geometry"]["geometry_types"] == ["Point"]
    rows = parquet.read().to_pylist()
    x, y = (np.array([r["bbox"][c] for r in rows]) for c in ("xmin", "ymin"))
    at = geo.hilbert(x, y, (x.min(), y.min(), x.max(), y.max()))
    order = [(h, r["key"].encode()) for h, r in zip(at, rows, strict=True)]
    assert order == sorted(order) and len(rows) == n
    assert check_file(file) == []


def test_the_hilbert_curve_is_that_of_the_fixtures(finished):
    for path in [
        *FIXTURES.glob("normalised/country=us/**/*.parquet"),
        *finished.root.rglob("part-0.parquet"),
    ]:
        rows = pq.ParquetFile(path).read().to_pylist()
        boxes = np.array([[r["bbox"][c] for c in geo.CORNERS] for r in rows]).T
        extent = (boxes[0].min(), boxes[1].min(), boxes[2].max(), boxes[3].max())
        at = geo.hilbert((boxes[0] + boxes[2]) / 2, (boxes[1] + boxes[3]) / 2, extent)
        assert (np.diff(at) >= 0).all()


def test_a_licence_keeps_a_source_out_of_the_public_profile(work, tmp_path):
    path = source(tmp_path, [({"ID": "1"}, lot(0)), ({"ID": "2"}, lot(1))])
    for change, rows in (
        ({"class": "restricted"}, 0),
        ({"class": "share-alike", "share-alike": True}, 2),
    ):
        data = json.loads(path.read_text())
        data["license"] |= change
        path.write_text(json.dumps(data))
        conform(path, work)
        report = write(path, work)
        assert (report.counts["parcels"], report.counts["publicParcels"]) == (2, rows)
    table(tmp_path, "t", "ID,USE\n1,a\n", {"use_code": "USE"})
    conform(path, work)
    report = write(path, work)
    assert report.counts["publicParcels"] == 0
    assert report.detail["withheldFromPublic"] == {"99001": "a share-alike source beside others"}


def test_two_share_alike_licences_do_not_share_a_public_file(work, tmp_path):
    path = source(tmp_path, [({"ID": "1"}, lot(0)), ({"ID": "2"}, lot(1))])
    joined = table(tmp_path, "t", "ID,USE\n1,a\n", {"use_code": "USE"})
    for file, url in ((path, "https://example.org/odbl"), (joined, "https://example.org/by-sa")):
        data = json.loads(file.read_text())
        data["license"] |= {"class": "share-alike", "share-alike": True, "url": url}
        file.write_text(json.dumps(data))
    conform(path, work)
    report = write(path, work)
    assert (report.counts["parcels"], report.counts["publicParcels"]) == (2, 0)
    reason = "share-alike sources with different licences"
    assert report.detail["withheldFromPublic"] == {"99001": reason}
    data["license"]["url"] = "https://example.org/odbl"
    joined.write_text(json.dumps(data))
    conform(path, work)
    assert write(path, work).counts["publicParcels"] == 2


# --- suppress --------------------------------------------------------------------------------


def listed(tmp_path, text):
    path = tmp_path / "list.csv"
    path.write_text(text, encoding="utf-8")
    return path


def test_without_a_list_nothing_changes(copy):
    before = {p: p.read_bytes() for p in copy.root.rglob("part-0.parquet")}
    report = suppress(copy)
    assert report.detail["applied"] is False and "nothing was suppressed" in report.warnings[0]
    assert before == {p: p.read_bytes() for p in copy.root.rglob("part-0.parquet")}


def test_keys_leave_both_profiles_and_stacks_shrink(copy, tmp_path, monkeypatch):
    path = listed(tmp_path, "key\nus/99005/05-0104-1\nus/99005/05-0201\nus/99005/none\n")
    monkeypatch.setenv("PARCELS_SUPPRESSION_LIST", str(path))
    before = tree(copy, "full")
    report = suppress(copy)
    assert (report.counts["suppressed"], report.counts["unmatchedKeys"]) == (3, 1)
    assert "05-" not in json.dumps(report.as_dict())
    for name in ("normalised", "full"):
        rows = tree(copy, name)
        gone = {"us/99005/05-0104-1", "us/99005/05-0201", "us/99005/05-0201#2"}
        assert before.keys() - rows.keys() == gone
        two, three = rows["us/99005/05-0104-2"], rows["us/99005/05-0104-3"]
        assert (two["stack_size"], two["stack_lead"], three["stack_lead"]) == (2, True, False)
        assert two["stack_id"] == three["stack_id"] == before[two["key"]]["stack_id"]
    assert check(copy).counts["problems"] == 0
    assert [check_file(p) for p in copy.root.rglob("part-0.parquet")] == [[], []]
    # A later write cannot bring the rows back.
    with pytest.raises(PipelineError, match="run conform"):
        write(RECORD, copy)
    suppress(copy, listed(tmp_path, "key\nus/99005/05-0104-3\n"))
    alone = tree(copy, "normalised")["us/99005/05-0104-2"]
    assert (alone["stack_id"], alone["stack_size"], alone["stack_lead"]) == (None, 1, True)


@pytest.mark.parametrize("key", ["05-0303", "05-0303#2", "05-0303#7"])
def test_a_listed_key_suppresses_every_row_of_its_number(copy, tmp_path, key):
    report = suppress(copy, listed(tmp_path, f"key\nus/99005/{key}\n"))
    assert report.counts == {
        "listedKeys": 1,
        "listedOwners": 0,
        "suppressed": 2,
        "unmatchedKeys": 0,
        "unmatchedOwners": 0,
    }
    for name in ("normalised", "full"):
        rows = tree(copy, name)
        assert len(rows) == 10 and not [k for k in rows if "05-0303" in k]


def test_a_number_that_looks_like_a_suffix(work, tmp_path):
    rows = [({"ID": i}, lot(n)) for n, i in enumerate(("A", "A#2", "A#1", "B"))]
    path = source(tmp_path, rows)
    conform(path, work)
    write(path, work)
    suppress(work, listed(tmp_path, "key\nus/99001/A#2\n"))
    assert set(tree(work, "normalised")) == {"us/99001/A#1", "us/99001/B"}


def test_an_owner_hash_finds_a_person_through_the_full_profile(copy, tmp_path):
    name = "The Sample Family Trust."
    digest = schema.owner_key("99005", name).rpartition("/")[2]
    other = schema.owner_key("99009", "JORDAN EXAMPLE")
    path = listed(tmp_path, f"owner_hash\n{digest}\n{other}\n")
    report = suppress(copy, path)
    assert (report.counts["suppressed"], report.counts["unmatchedOwners"]) == (3, 1)
    assert not [k for k in tree(copy, "normalised") if "0104" in k]
    shutil.rmtree(copy.path("full"))
    with pytest.raises(PipelineError, match="need the full profile"):
        suppress(copy, path)


def test_a_partition_that_empties_goes(copy, tmp_path):
    keys = "\n".join(tree(copy, "full"))
    suppress(copy, listed(tmp_path, f"key\n{keys}\n"))
    assert not list(copy.path("normalised").iterdir()) and not list(copy.path("full").iterdir())


@pytest.mark.parametrize(
    ("text", "message"),
    [
        ("name\nx\n", "needs a column"),
        ("key\n", "is empty"),
        ("key\nSECRET\n", "line 2: no key"),
        ("owner_hash\nJORDAN EXAMPLE\n", "line 2: no hash"),
    ],
)
def test_a_bad_list_is_refused_without_repeating_it(copy, tmp_path, text, message):
    with pytest.raises(PipelineError, match=message) as e:
        suppress(copy, listed(tmp_path, text))
    assert "SECRET" not in str(e.value) and "JORDAN" not in str(e.value)


def test_a_list_in_the_repository_is_refused(copy):
    with pytest.raises(PipelineError, match="inside the repository"):
        suppress(copy, ROOT / "parcels/list.csv")


def test_a_list_that_fails_leaves_no_public_tree(copy, tmp_path):
    with pytest.raises(PipelineError, match="cannot be read"):
        suppress(copy, tmp_path / "nofile.csv")
    assert not copy.path("normalised").exists() and tree(copy, "full")


def test_a_run_reads_the_list_before_anything_else(work, tmp_path):
    def refuse(*_):
        raise AssertionError("a request was sent")

    with pytest.raises(PipelineError, match="cannot be read"):
        run(RECORD, work, suppression=tmp_path / "nofile.csv", client=Client(refuse, sleep=refuse))
    assert read_json(work.path("reports/run.json"))["stages"] == {}
    assert [p.name for p in work.root.iterdir()] == ["reports"]


# --- check -----------------------------------------------------------------------------------


def test_check_passes_the_normalised_fixtures(work):
    report = check(work, [FIXTURES / "normalised", FIXTURES / "full"])
    assert report.counts == {"files": 5, "parcels": 86, "problems": 0} and not report.warnings


def tamper(path, change):
    file = pq.ParquetFile(path)
    metadata, rows = dict(file.metadata.metadata), file.read().to_pylist()
    rows = change(rows, metadata) or rows
    fields = file.schema_arrow.with_metadata(
        {k: v for k, v in metadata.items() if k != b"ARROW:schema"}
    )
    pq.write_table(pa.Table.from_pylist(rows, schema=fields), path, compression="zstd")


def first(**values):
    return lambda rows, _: rows[0].update(values)


def remember(key, value):
    return lambda _, metadata: metadata.update({key: value})


MOVED = shapely.to_wkb(shapely.box(0, 0, 1, 1))


@pytest.mark.parametrize(
    ("change", "rule"),
    [
        (
            first(owner_name="JORDAN EXAMPLE", owner_kind="company"),
            "an owner name that must be withheld",
        ),
        (
            first(owner_name="JORDAN EXAMPLE", owner_kind=None),
            "an owner name without an owner_kind",
        ),
        (first(key="us/99005/other"), "id is not the key"),
        (
            first(key="us/99005/x#1", id="us/99005/x#1", parcel_id="x"),
            "key is not made of its parts",
        ),
        (lambda rows, _: rows + rows[:1], "key is not unique"),
        (first(jurisdiction="99006"), "jurisdiction differs from the partition"),
        (first(retrieved=None), "retrieved is null"),
        (first(address=""), "address is an empty string"),
        (first(lot_area_m2=float("nan")), "lot_area_m2 is not finite"),
        (first(use_class="house"), "use_class is not one of its values"),
        (first(land_value=1.0, value_kind=None), "value_kind is not set exactly when a value is"),
        (first(tax_amount=1.0, currency=None), "money without a currency"),
        (first(last_sale_month=13), "last_sale_month is not a month of a year"),
        (first(area_block="12"), "area_block does not match its pattern"),
        (first(area_lad="E09000033"), "area_lad is set in another country"),
        (first(geometry=b"no"), "geometry is not WKB"),
        (first(geometry=MOVED), "bbox does not cover the geometry"),
        (
            first(geometry=shapely.to_wkb(shapely.LineString([(0, 0), (1, 1)]))),
            "geometry is not a Polygon, MultiPolygon or Point",
        ),
        (
            lambda rows, _: rows[0].update(
                geometry=shapely.to_wkb(shapely.reverse(shapely.from_wkb(rows[0]["geometry"])))
            ),
            "geometry is not in its stored form",
        ),
        (first(stack_size=9), "the stack columns do not describe the stack"),
        (remember(b"parcels:schema", b"9.0"), "parcels:schema is '9.0'"),
        (remember(b"parcels:profile", b"none"), "parcels:profile is 'none'"),
        (remember(b"parcels:sources", b"[]"), "source us-zz-raw-parcels is not in parcels:sources"),
        (remember(b"geo", b"{}"), "geo is not GeoParquet metadata with a bbox covering"),
    ],
)
def test_check_finds_a_tampered_file(copy, change, rule):
    (path,) = copy.path("normalised").rglob("*.parquet")
    tamper(path, change)
    report = check(copy)
    assert rule in [p["rule"] for p in report.detail["problems"]]
    assert "JORDAN" not in json.dumps(report.as_dict())
    # The reference check of the contract agrees that the file is broken.
    if change is not None and b"no" != pq.ParquetFile(path).read()["geometry"][0].as_py():
        assert check_file(path)


def test_a_full_file_among_the_public_ones_is_found(copy):
    (public,), (full,) = (list(copy.path(t).rglob("*.parquet")) for t in ("normalised", "full"))
    shutil.copy(full, public)
    assert "a file of the full profile" in [p["rule"] for p in check(copy).detail["problems"]]


def test_check_fails_the_command(copy):
    command = [sys.executable, "-m", "parcels.pipeline", "check", "--work", str(copy.root)]
    assert subprocess.run(command, cwd=ROOT, capture_output=True, check=False).returncode == 0
    (path,) = copy.path("normalised").rglob("*.parquet")
    tamper(path, first(owner_name="JORDAN EXAMPLE", owner_kind="government"))
    done = subprocess.run(command, cwd=ROOT, capture_output=True, text=True, check=False)
    assert done.returncode == 1 and "must be withheld" in done.stdout


# --- run ------------------------------------------------------------------------------------


def test_run_from_the_command_line(tmp_path):
    path = listed(tmp_path, "key\nus/99005/05-0103\n")
    done = subprocess.run(
        [
            sys.executable,
            "-m",
            "parcels.pipeline",
            "run",
            str(RECORD),
            "--work",
            str(tmp_path / "w"),
            "--blocks",
            str(BLOCKS),
            "--delay",
            "0",
        ],
        cwd=ROOT,
        capture_output=True,
        text=True,
        env={**os.environ, "PARCELS_SUPPRESSION_LIST": str(path)},
        check=False,
    )
    assert done.returncode == 0, done.stderr
    report = json.loads(done.stdout)
    assert report["ok"] and report["counts"] == {
        "features": 17,
        "parcels": 12,
        "suppressed": 1,
        "problems": 0,
    }
    assert list(report["stages"]) == [
        "probe us-zz-raw-parcels",
        "probe us-zz-raw-tax-roll",
        "fetch us-zz-raw-parcels",
        "fetch us-zz-raw-tax-roll",
        "conform",
        "stamp",
        "write",
        "suppress",
        "check",
    ]
    assert not (tmp_path / "w/tmp/conform").exists()


def test_a_run_that_stops_leaves_its_report(work, tmp_path):
    path = source(tmp_path, [({"ID": "1"}, None)])
    with pytest.raises(PipelineError, match="no parcel is left"):
        run(path, work)
    report = read_json(work.path("reports/run.json"))
    assert report["ok"] is False and "no parcel is left" in report["error"]


@pytest.mark.skipif("PARCELS_SLOW" not in os.environ, reason="set PARCELS_SLOW=1")
def test_a_county_stays_within_bounds(tmp_path):
    script = ROOT / "parcels/tests/synthetic.py"
    done = subprocess.run(
        [sys.executable, script, tmp_path, "--rows", "300000"],
        capture_output=True,
        text=True,
        check=True,
    )
    figures = json.loads(done.stdout)
    print(figures)
    assert figures["seconds"]["total"] < 300 and figures["peak_mb"] < 4096
