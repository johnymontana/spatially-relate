import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

import pytest  # noqa: E402


@pytest.fixture(autouse=True)
def no_suppression_list(monkeypatch):
    monkeypatch.delenv("PARCELS_SUPPRESSION_LIST", raising=False)


@pytest.fixture
def work(tmp_path):
    from parcels.pipeline.work import Work

    return Work(tmp_path / "work", memory="1GB")
