"""Check repair proposals, refusal cases and saved comparison integrity with KiCad 10."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
EXE = ROOT / "target/release" / ("pcbworkbench.exe" if os.name == "nt" else "pcbworkbench")
sys.path.insert(0, str(ROOT / "examples"))


def exercise(tmp):
    projects, reports = tmp / "projects", tmp / "reports"
    os.environ.update(WORKBENCH_PROJECTS=str(projects), WORKBENCH_OUTPUT=str(reports),
                      PCB_WORKBENCH_CACHE=str(tmp / "cache"))
    clean = shutil.copytree(ROOT / "samples/01_Twin_RC", projects / "clean")
    board = next(clean.glob("*.kicad_pcb"))
    original = board.read_text()
    gap = "".join(line for line in original.splitlines(True)
                  if "0c47c99b-7a4b-5b62-a072-cdc2cfb5ee75" not in line)
    end = '775bf3ed-1825-56e7-a219-69ffbd5e1e74"))'
    b = original.index(end) + len(end)
    a = original.rindex('(pad "2"', 0, b)
    missing = original[:a] + original[b:]
    wrong = original[:a] + original[a:b].replace('pad "2"', 'pad "3"') + original[b:]
    locked = gap.replace('(at 154.85 101.19 0)', '(locked yes) (at 154.85 101.19 0)')
    for case, text in dict(gap=gap, missing=missing, wrong=wrong, locked=locked).items():
        folder = shutil.copytree(clean, projects / case)
        (folder / board.name).write_text(text)

    def snapshot():
        return {f: f.read_bytes() for f in projects.rglob("*") if f.is_file()}

    def cli(*args, code=0):
        r = subprocess.run([EXE, *args, "--out", reports, "--json"], text=True,
                           capture_output=True, timeout=120)
        assert r.returncode == code, (r.returncode, r.stdout, r.stderr)
        return json.loads(r.stdout)

    before = snapshot()
    for case in ("clean", "missing", "wrong", "locked"):
        result = cli("repair-open", projects / case, "--net", "/OUT1", code=2)
        data = result["data"]
        assert result["assessment"] == "blocked" and data["error"] == "repair_blocked", result
        assert "candidate" not in data and not list(reports.glob("*/candidate"))
        if case in ("missing", "wrong"):
            group, = data["problem_groups"]
            assert group["family"] == "P02" and len(group["issue_keys"]) == 3
            assert group["segment"] is None and ("Found pad 3" in group["reason"]) == (case == "wrong")
            expected = cli("get-item", projects / case, "--id", group["links"][0][1])["data"]
            assert expected["type"] == "expected_pad" and expected["position_nm"] == [157390000, 101190000]
    print("PASS intact board, missing and renumbered pads, locked geometry", flush=True)

    strict = cli("repair-open", projects / "gap", "--net", "/OUT1", "--profile", "strict", code=2)
    assert strict["assessment"] == "blocked" and strict["data"]["coverage"]["drc_ignored"]
    assert not strict["data"]["comparison"]["verified_fix"]
    import client
    try:
        client.initialize()
        revision = client.call("open_project", path="gap")["revision"]
        job = client.call("repair_open", path="gap", revision=revision, net="/OUT1")
        job_id = job["data"]["job_id"]
        deadline = time.monotonic() + 120
        while job["execution"] in ("queued", "running"):
            assert time.monotonic() < deadline
            time.sleep(.1)
            job = client.call("get_job", job_id=job_id)
        assert job["assessment"] == "passed" and job["freshness"] == "current", job
        data = job["data"]
        proof = data["comparison"]["repair"]
        assert proof["terminal_mapping_unchanged"] and proof["only_planned_segment_added"]
        assert (proof["islands_before"], proof["islands_after"]) == (2, 1)
        assert proof["segment"]["width_nm"] == 280000
        assert data["comparison"]["verified_fix"] and data["comparison"]["new"] == 0
        assert data["comparison"]["resolved"] == 1 and snapshot() == before
        for target in [Path(data["changes"]), Path(data["candidate"]).with_suffix(".kicad_pcb"),
                       projects / "gap" / board.name]:
            saved = target.read_bytes()
            target.write_bytes(saved + b" ")
            stale = client.call("get_job", job_id=job_id)
            assert stale["freshness"] == "stale" and not stale["data"]["comparison"]["verified_fix"]
            target.write_bytes(saved)
        assert cli("get-job", job_id)["data"]["comparison"]["verified_fix"]
    finally:
        client.p.stdin.close()
        client.p.wait(timeout=10)
    assert snapshot() == before
    print("PASS strict block, MCP repair, exact delta, stale input and candidate tamper rejection")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        exercise(Path(folder))
