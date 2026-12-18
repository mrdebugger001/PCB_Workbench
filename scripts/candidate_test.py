"""Exercise candidate review on disposable Twin RC faults with real KiCad and ngspice."""
import hashlib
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
SAMPLE = ROOT / "samples/01_Twin_RC"
LABEL = ROOT / "examples/twin-label.json"
OP = ROOT / "examples/twin-op.json"


def run(tmp):
    projects = tmp / "projects"
    reports = tmp / "reports"
    os.environ.update(PCB_WORKBENCH_CACHE=str(tmp / "cache"),
                      WORKBENCH_PROJECTS=str(projects), WORKBENCH_OUTPUT=str(reports))

    def cli(*args, code=0):
        p = subprocess.run([EXE, *map(str, args), "--out", reports, "--json"],
                           capture_output=True, text=True, timeout=240)
        assert p.returncode == code, (args, p.returncode, p.stdout, p.stderr)
        return json.loads(p.stdout)

    def compare(a, b, reason=None):
        r = cli("compare-reports", a, b, code=2 if reason else 0)["data"]
        assert r["comparable"] == (reason is None) and not r["verified_fix"], r
        if reason:
            assert reason in r["reasons"], r
        return r

    def snapshot(folder):
        return {p: hashlib.sha256(p.read_bytes()).hexdigest()
                for p in folder.rglob("*") if p.is_file()}

    clean = shutil.copytree(SAMPLE, projects / "clean")
    before = snapshot(clean)
    plans = cli("twin-examples", clean)
    label = json.loads(Path(plans["data"]["plan"]).read_text())
    assert label["revision"] == plans["revision"]
    for spec in (OP, plans["data"]["spec"]):
        sim = cli("simulate", clean, "--spec", spec)
        assert sim["assessment"] == "passed" and not sim["data"]["design_verified"]
        assert set(sim["data"]["validated_component_values"]) == {"R1", "R2", "C1", "C2"}
    edited = tmp / "plan.json"
    template = json.loads(LABEL.read_text())
    template["additions"][0]["text"] = "EDITED"
    edited.write_text(json.dumps(template))
    assert cli("review-candidate", clean, "--plan", edited, code=2)["data"]["error"] == "stale_revision"
    review = cli("review-candidate", clean, "--plan", LABEL)["data"]
    assert review["comparison"]["comparable"] and not review["comparison"]["resolved"], review
    assert before == snapshot(clean)
    baseline, child = review["baseline_report"], review["report"]
    different_order = cli("check", clean, "--checks", "parity,erc,drc")["data"]["report"]
    compare(different_order, child)
    partial = cli("check", clean, "--checks", "drc")["data"]["report"]
    compare(partial, child, "check_set_mismatch")
    other = shutil.copytree(SAMPLE, projects / "other")
    unrelated = cli("check", other)["data"]["report"]
    compare(unrelated, child, "unrelated_projects_or_revisions")
    for file, reason in [(review["manifest"], "invalid_candidate_manifest"),
                         (review["changes"], "invalid_candidate_manifest"),
                         (child, "unrecognized_or_modified_report"),
                         (Path(child).with_name("drc.json"), "missing_or_modified_artifacts"),
                         (Path(review["candidate"]).with_suffix(".kicad_pcb"), "stale_or_inaccessible_project")]:
        path = Path(file)
        content = path.read_bytes()
        path.write_bytes(content + b" ")
        compare(baseline, child, "candidate:" + reason)
        path.write_bytes(content)
    # A valid JSON report with a missing completed check cannot clear coverage.
    data = json.loads(Path(child).read_bytes())
    data["completed"].remove("parity")
    original = Path(child).read_bytes()
    Path(child).write_text(json.dumps(data))
    compare(baseline, child, "candidate:incomplete_checks_or_coverage")
    Path(child).write_bytes(original)
    compare(baseline, child)
    deck = other / "filter.cir"
    deck.write_bytes(deck.read_bytes() + b"\n")
    assert cli("twin-examples", other, code=2)["data"]["error"] == "stale_revision"
    print("PASS portable examples, benign label, normalized order, scope, unrelated copy and tamper rejection", flush=True)

    gap = shutil.copytree(SAMPLE, projects / "gap")
    board = next(gap.glob("*.kicad_pcb"))
    lines = board.read_text().splitlines(True)
    segment, = [line for line in lines if "0c47c99b-7a4b-5b62-a072-cdc2cfb5ee75" in line]
    lines.remove(segment)
    board.write_text("".join(lines))
    before = snapshot(gap)
    for args in [("twin-examples", gap), ("simulate", gap, "--spec", OP),
                 ("review-candidate", gap, "--plan", plans["data"]["plan"])]:
        assert cli(*args, code=2)["data"]["error"] == "stale_revision"
    revision = cli("inspect", gap)["revision"]
    repair = dict(revision=revision, additions=[dict(op="segment", net="/OUT1", layer="F.Cu",
                  start_nm=[157390000, 101190000], end_nm=[161200000, 101190000], width_nm=280000)])
    edited.write_text(json.dumps(repair))
    repaired = cli("review-candidate", gap, "--plan", edited)["data"]
    diff = compare(repaired["baseline_report"], repaired["report"])
    assert [i["rule"] for i in diff["resolved"]] == ["unconnected_items"] and not diff["new"]
    strict = cli("review-candidate", gap, "--plan", edited, "--profile", "strict", code=2)
    assert strict["assessment"] == "blocked" and strict["data"]["coverage"]["drc_ignored"]
    assert not strict["data"]["comparison"]["comparable"]
    compare(strict["data"]["baseline_report"], repaired["report"], "profile_mismatch")
    assert before == snapshot(gap)
    (gap / "01_Twin_RC.kicad_dru").write_text("(version 1)\n")
    compare(repaired["baseline_report"], repaired["report"], "candidate:stale_or_inaccessible_parent")
    print("PASS /OUT1 copy repair and strict coverage block", flush=True)

    missing = shutil.copytree(SAMPLE, projects / "missing")
    pcb = next(missing.glob("*.kicad_pcb"))
    text = pcb.read_text()
    pad_end = '775bf3ed-1825-56e7-a219-69ffbd5e1e74"))'
    end = text.index(pad_end) + len(pad_end)
    start = text.rindex('(pad "2"', 0, end)
    pcb.write_text(text[:start] + text[end:])
    before = snapshot(missing)
    label["revision"] = cli("inspect", missing)["revision"]
    sys.path.insert(0, str(ROOT / "examples"))
    import client
    try:
        client.initialize()
        call = client.call
        job = call("review_candidate", path="missing", plan=label, profile="strict")
        job_id = job["data"]["job_id"]
        deadline = time.monotonic() + 240
        while job["execution"] in ("queued", "running"):
            assert time.monotonic() < deadline
            time.sleep(.15)
            job = call("get_job", job_id=job_id)
        assert job["assessment"] == "violated", job
        path = job["data"]["report"]
        report = call("get_report", path=path)
        assert report["freshness"] == "current" and report["data"]["profile"] == "strict"
        issues = report["data"]["issues"]["items"]
        assert {"track_dangling", "net_conflict", "lib_footprint_mismatch"} <= {i["rule"] for i in issues}
        assert call("explain_issue", path=path, issue_key=issues[0]["key"])["freshness"] == "current"
        assert call("compare_reports", base=baseline, candidate=child)["data"]["comparable"]
        try:
            call("open_project", path=job["data"]["candidate"])
            raise AssertionError("candidate must remain outside the project root")
        except ValueError as exc:
            assert "outside_root" in str(exc)
        assert before == snapshot(missing)
        pcb.write_text(text)
        assert call("get_job", job_id=job_id)["freshness"] == "stale"
        assert call("get_report", path=path)["freshness"] == "stale"
        assert call("explain_issue", path=path, issue_key=issues[0]["key"])["freshness"] == "stale"
        stale = call("compare_reports", base=job["data"]["baseline_report"], candidate=path)
        assert not stale["data"]["comparable"] and "candidate:stale_or_inaccessible_parent" in stale["data"]["reasons"]
    finally:
        client.p.stdin.close()
        client.p.wait(timeout=10)
    print("PASS R2.2 pad fault, MCP report access, project boundary and parent invalidation")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="Workbench review ") as folder:
        run(Path(folder))
