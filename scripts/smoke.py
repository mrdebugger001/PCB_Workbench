"""Real engines, release binaries. Run from workspace root after generating fixtures."""
import json, subprocess, sys, pathlib, os, shutil, tempfile, hashlib,time
from pathlib import Path
bin=Path("target/release/pcbworkbench"+(".exe" if os.name=="nt" else ""))
def cli(*args,expect=(0,),env=None):
    t=time.perf_counter()
    r=subprocess.run([bin,*args,"--json"],capture_output=True,timeout=240,encoding='utf8',env=env)
    data=json.loads(r.stdout)
    print(*args,r.returncode,data["execution"],data["assessment"],round(time.perf_counter()-t,3),flush=True)
    assert r.returncode in expect,(r.stderr,data)
    return data
def digest(path):
    return {str(f):hashlib.sha256(f.read_bytes()).hexdigest() for f in Path(path).rglob('*') if f.is_file()}
def specs(rev):
    for name,deck,analysis,lo,hi in [
        ("divider","divider",{"kind":"op"},2.4999,2.5001),
        ("dc","divider",{"kind":"dc","source":"V1","start":0,"stop":4,"step":1},1.999,2.001),
        ("ac","rc",{"kind":"ac","points":100,"start_hz":1,"stop_hz":159.15494},.707,.708),
        ("rc","rc",{"kind":"transient","step_s":1e-5,"stop_s":.001},3.15,3.17)]:
        yield name,dict(revision=rev,deck=deck+".cir",analysis=analysis,pin_map={"V1":["in","0"],"R1":["in","out"],"R2" if deck=="divider" else "C1":["out","0"]},parameters={"_res":1000} if deck=="divider" else {},observe=["out"],expected_last_v={"out":[lo,hi]})
def run():
    before=digest("fixtures")
    p="fixtures/pair"
    cap=cli("doctor")["data"]
    rev=cli("inspect",p)["revision"]
    assert cli("inspect","fixtures/repeated")["data"]["counts"]["sheets"]==3
    if 'error' in cap['ngspice']:print("SKIP",cap['ngspice'])
    else:
        for name,s in specs(rev):
            file=Path('examples',name+'.json')
            file.write_text(json.dumps(s,indent=2)+'\n')
            result=cli("simulate",p,"--spec",file)
            assert result["assessment"]=="passed",result
            print(result["data"]["measurements"])
    if "error" in cap["kicad"]:
        print("SKIP",cap["kicad"]);return
    checks=cli("check",p)
    assert checks["data"]["completed"]==["erc","drc","parity"]
    assert cli("query",p,"--kind","nets")["data"]["total"]==3
    for kind in ("schematic","board","netlist","bom"):
        assert cli("export",p,"--kind",kind)["data"]["artifacts"]
    v=cli("check","fixtures/violations",expect=(5,))
    assert v["data"]["checks"]["erc"]==v["data"]["checks"]["drc"]=="violated"
    assert cli("report",v["data"]["report"],"--limit","1",expect=(5,))["data"]["issues"]["truncated"]
    bad=cli("check","fixtures/unannotated","--checks","parity",expect=(2,))
    assert bad["assessment"]=="blocked"
    m=cli("export","fixtures/zone","--kind","manufacturing")
    manifest=Path(m["data"]["report"])
    e=json.loads(manifest.read_text())
    assert e["prepared_board"]!=e["source_board"] and e["prepared_board"]==e["artifacts"]["prepared.kicad_pcb"]
    assert "filled_polygon" in (manifest.parent/"prepared.kicad_pcb").read_text()
    assert any(x.endswith("drl") for x in e["artifacts"])
    assert any("gerbers" in x for x in e["artifacts"])
    assert before==digest("fixtures")
    print("PASS engines, simulation, source preservation")
if __name__=="__main__":run()
