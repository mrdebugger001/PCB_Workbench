"""Verify hashes, CLI, isolated edits, stdio host and the native app after extraction."""
import hashlib,json,os,subprocess,sys,tempfile,zipfile
from pathlib import Path
root=Path(__file__).resolve().parents[1]
archive=root/"dist"/"PCB-Workbench-0.1.0-windows-x64.zip"
def run(*args):
    return subprocess.check_output(args,cwd=work,timeout=200)
def cli(*args):
    return json.loads(run(work/"pcbworkbench.exe",*args,"--json"))
with tempfile.TemporaryDirectory(prefix="PCB Workbench ") as td:
    work=Path(td)/archive.stem
    with zipfile.ZipFile(archive) as z:z.extractall(td)
    lines=(work/"SHA256SUMS.txt").read_text(encoding="utf8").splitlines()
    for line in lines:
        expected,name=line.split("  ",1)
        assert hashlib.sha256((work/name).read_bytes()).hexdigest()==expected,name
    assert not any(p for p in work.rglob("*") if "TriCore" in p.name)
    print(len(lines),"file hashes verified",flush=True)
    data=json.loads((work/"docs/validation.json").read_text(encoding="utf8"))
    for item in data["samples"]:
        project=Path("samples")/item["sample"]["name"]
        result=cli("inspect",project)
        assert result["revision"]==item["desktop"]["revision"],result
        assert result["data"]["counts"]==item["counts"]
    print("All project revisions matched",flush=True)
    src=Path("samples/01_Twin_RC")
    revision=cli("inspect",src)["revision"]
    assert cli("simulate",src,"--spec","examples/twin-op.json")["assessment"]=="passed"
    print("Packaged simulation passed",flush=True)
    assert cli("review-candidate",src,"--plan","examples/twin-label.json")["assessment"]=="passed"
    assert cli("inspect",src)["revision"]==revision
    print("Packaged candidate checks passed",flush=True)
    run(sys.executable,"examples/client.py")
    print("Packaged MCP client passed",flush=True)
    env=dict(os.environ,PCB_GUI_VALIDATE=str(work/"desktop.json"))
    subprocess.run([work/"pcbworkbench-gui.exe",work/"samples/04_CellSense_16"],cwd=work,env=env,timeout=235,check=True)
    desktop=json.loads((work/"desktop.json").read_bytes())
    assert desktop["passed"] and desktop["nets"]==80,desktop
    print("PASS desktop, archive and headless smoke tests")
