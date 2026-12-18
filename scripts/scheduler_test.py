"""Exercise the release MCP/CLI job store and real KiCad jobs in a disposable project."""
import importlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "examples"))


def exercise(tmp):
    source = shutil.copytree(ROOT / "samples/01_Twin_RC", tmp / "projects/twin")
    out = tmp / "runs"
    os.environ.update(WORKBENCH_PROJECTS=str(source.parent), WORKBENCH_OUTPUT=str(out),
                      PCB_WORKBENCH_CACHE=str(tmp / "cache"))
    import client

    def cli(*args, code=0):
        p = subprocess.run([client.exe, *args, "--out", out, "--json"],
                           capture_output=True, text=True, timeout=120)
        assert p.returncode == code, (p.stdout, p.stderr)
        return json.loads(p.stdout)

    def wait(job):
        deadline = time.monotonic() + 90
        while job["execution"] in ("queued", "running"):
            assert time.monotonic() < deadline
            time.sleep(.05)
            job = client.call("get_job", job_id=job["data"]["job_id"])
        return job

    def close():
        client.p.stdin.close()
        assert client.p.wait(timeout=10) == 0

    try:
        client.initialize()
        args = dict(path="twin", revision=client.call("open_project", path="twin")["revision"])
        checks = ["erc", "parity", "drc"]
        first = client.call("run_checks", **args, checks=checks)
        second = client.call("run_checks", **args, checks=checks[::-1])
        third = client.call("run_checks", **args, checks=checks)
        wait_id = third["data"]["job_id"]
        cancelled = wait(client.call("cancel_job", job_id=wait_id))
        assert cancelled["execution"] == "cancelled", cancelled
        a, b = wait(first), wait(second)
        assert a["assessment"] == b["assessment"] == "passed", (a, b)
        assert a["data"]["report"] == b["data"]["report"]
        assert a["data"]["coalesced"] != b["data"]["coalesced"]
        job_id = a["data"]["job_id"]
        close()
        importlib.reload(client)
        client.initialize()
        stored = client.call("get_job", job_id=job_id)
        assert stored["data"] == cli("get-job", job_id)["data"] == a["data"]
        repeated = cli("diagnose", source, "--profile", "project")
        for field in ("checks", "profile", "coverage", "counts", "issues"):
            assert repeated["data"][field] == stored["data"][field], field
        review = ("review-candidate", source, "--plan", ROOT / "examples/twin-label.json",
                  "--job-id", "once")
        result = cli(*review)
        assert result["data"]["comparison"]["comparable"]
        assert cli(*review, code=2)["data"]["error"] == "invalid_request"
        assert len(list(out.glob("*/candidate"))) == 1
        assert client.call("get_job", job_id="once")["freshness"] == "current"
        (source / "01_Twin_RC.kicad_dru").write_text("(version 1)\n")
        for key in (job_id, "once"):
            assert client.call("get_job", job_id=key)["freshness"] == "stale"
        print("PASS shared checks, subscriber cancellation, MCP restart, CLI parity, duplicate prevention and stale parent")
    finally:
        close()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        exercise(Path(folder))
