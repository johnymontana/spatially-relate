"""Coverage and opt-in sale joins of the candidate HM Land Registry records."""

from pathlib import Path

import pytest

from parcels.pipeline.record import load, tables_of

GB = Path(__file__).resolve().parents[1] / "sources/gb"


@pytest.mark.parametrize("region, prefix, count", [("eng", "E", 296), ("wls", "W", 22)])
def test_inspire_defaults_to_polygons(region, prefix, count):
    folder = GB / region
    geometry = load(folder / "inspire.json")
    assert len(geometry.parts) == len({url for _, url in geometry.parts}) == count
    assert all(code.startswith(prefix) for code, _ in geometry.parts)
    assert tables_of(geometry) == []
    link, sale = tables_of(geometry, [folder / "inspire-lookup.json", folder / "price-paid.json"])
    assert link.access["header"] == ["transaction_id", "inspire_id"]
    assert len(sale.access["header"]) == 16
    assert sale.data["via"] == {"source": link.id, "field": "transaction_id", "unique": True}
    assert set(sale.conform) == {"last_sale_date", "last_sale_price"}
    assert all(t.access["protocol"] == "file" for t in [link, sale])
