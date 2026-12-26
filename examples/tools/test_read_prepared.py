"""Exercise the small client with Python process-launch entry points disabled."""

import os
import subprocess

import pytest
import relate

import read_prepared


def test_prepared_snapshot_without_processes(tmp_path, monkeypatch):
    path = str(tmp_path / "places")
    db = relate.connect(path)
    try:
        db.execute("CREATE (:Place {key: 'Pioneer Courthouse'})-[:NEAR]->(:Place {key: 'Pioneer Square'})")
    finally:
        db.close()

    def unavailable(*args, **kwargs):
        pytest.fail("the embedded reader tried to launch a command")

    for namespace, names in [(os, ["system", "fork", "posix_spawn", "posix_spawnp", "execv", "execve"]),
                             (subprocess, ["Popen", "run"])]:
        for name in names:
            monkeypatch.setattr(namespace, name, unavailable, raising=False)

    assert read_prepared.read(path, "Pioneer Square")["nearby"] == ["Pioneer Courthouse"]
    assert read_prepared.read(path, "' OR true")["nearby"] == []
    with pytest.raises(ValueError, match="Unavailable"):
        read_prepared.read(path, "Pioneer Square", "compute-routes")
    db = relate.connect(path, read_only=True)
    try:
        with pytest.raises(relate.exceptions.OperationalError, match="WriteOnReadOnly"):
            db.execute("CREATE (:Mutation)")
    finally:
        db.close()
