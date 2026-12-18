"""Drive the native Agent panel with disposable Twin RC projects and capture its receipts."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
GUI = ROOT / "target/release" / ("pcbworkbench-gui.exe" if os.name == "nt" else "pcbworkbench-gui")
SAMPLE = ROOT / "samples/01_Twin_RC"


def snapshot(path):
    return {p.relative_to(path): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in path.rglob("*") if p.is_file()}


def exercise(tmp, provider, case, dest):
    project = shutil.copytree(SAMPLE, tmp / "project")
    pcb = next(project.glob("*.kicad_pcb"))
    if case in ("gap", "explain", "repair"):
        lines = pcb.read_text().splitlines(True)
        segment, = [s for s in lines if "0c47c99b-7a4b-5b62-a072-cdc2cfb5ee75" in s]
        lines.remove(segment)
        pcb.write_text("".join(lines))
    if case == "missing":
        text = pcb.read_text()
        pad_end = '775bf3ed-1825-56e7-a219-69ffbd5e1e74"))'
        end = text.index(pad_end) + len(pad_end)
        pcb.write_text(text[:text.rindex('(pad "2"', 0, end)] + text[end:])
    before = snapshot(project)
    log = tmp / "capture.json"
    env = {k: v for k, v in os.environ.items()
           if not k.startswith("PCB_GUI_") and k != "PCB_WORKBENCH_SESSION"}
    env.update(PCB_GUI_VALIDATE=str(log), PCB_GUI_CHAT=provider,
               PCB_WORKBENCH_CACHE=str(tmp / "cache"), XDG_DATA_HOME=str(tmp / "xdg"))
    if case == "offline":
        env.update(PCB_GUI_CHAT="fedora", PCB_TRAINING_ROOT=str(tmp / "absent"))
    if case != "gap":
        env["PCB_GUI_" + case.upper()] = "1"
    subprocess.run([GUI, project], env=env, timeout=235, check=True)
    result = json.loads(log.read_text())
    assert result["passed"], result
    assert before == snapshot(project)
    turns = result["turns"]
    if case == "gap":
        stopped, first, second, diagnosis = turns
        assert stopped["failed"] and stopped["answer"].startswith("Stopped")
        assert first["net"] == "/RET1" and second["net"] == "/OUT1"
        assert not set(x[1] for x in first["links"]).intersection(x[1] for x in second["links"])
        assert [r["tool"] for r in diagnosis["receipts"]] == ["trace_net", "run_checks", "netlist"]
        assert diagnosis["receipts"][1]["checks"] == dict(erc="passed", drc="violated", parity="passed")
    if case == "missing":
        assert "No board pad matches schematic terminal R2.2" in turns[-1]["answer"]
    if case == "repair":
        assert result["verified_fix"] and result["overlay"]["net"] == "/OUT1"
        proof = turns[-1]["receipts"][0]["comparison"]["repair"]
        assert proof["islands_before"] == 2 and proof["islands_after"] == 1
    if case == "build":
        assert turns[-1]["receipts"][0]["tool"] == "review_candidate"
    for turn in turns:
        if turn["failed"]:
            assert case in ("gap", "offline") and turn is turns[0], (case, turns)
            continue
        if provider == "fedora":
            decision = turn["decision"].get("decision", turn["decision"])
            assert decision["identity"]["adapter"].startswith("6ea3d4f6")
            assert len(decision["proof"]) >= 2
            assert all(p["delta"] > p["repeat"] for p in decision["proof"])
        for r in turn["receipts"]:
            assert r["freshness"] == "current" and r["execution"] == "completed"
            for key in ("report", "baseline"):
                if r.get(key):
                    report = Path(r[key])
                    assert report.is_file()
                    r[key] = str(report.relative_to(tmp))
    name = dest / f"{provider}-{case}"
    name.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(log.with_suffix(".png"), name.with_suffix(".png"))
    name.with_suffix(".json").write_text(json.dumps(result, indent=2, ensure_ascii=False))
    print("PASS", provider, case, result["elapsed_ms"], "ms", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--provider", choices=["guided", "fedora", "ollama"], default="guided")
    parser.add_argument("--case", choices=["gap", "build", "missing", "probe", "offline", "explain", "repair"], action="append")
    parser.add_argument("--out", type=Path, default=ROOT / "target/validation/wb-02-03")
    args = parser.parse_args()
    for test in args.case or ["gap", "missing", "build", "probe", "explain", "offline"]:
        with tempfile.TemporaryDirectory() as folder:
            exercise(Path(folder), args.provider, test, args.out)
