"""Run the native GUI with explicit desktop validation. Requires a desktop session."""
from pathlib import Path
import argparse, json, subprocess, os, hashlib
root=Path(__file__).resolve().parents[1]
parser=argparse.ArgumentParser()
parser.add_argument("--gui",type=Path,default=root/"target/release"/("pcbworkbench-gui.exe" if os.name=="nt" else "pcbworkbench-gui"))
parser.add_argument("--extra",type=Path)
parser.add_argument("--page",type=str,default="1")
parser.add_argument("--only",type=str,default="")
parser.add_argument("--out",type=Path,default=root/"target/validation/desktop")
a=parser.parse_args()
def digest(d):
    return {p:hashlib.sha256(p.read_bytes()).hexdigest() for p in d.rglob('*') if p.is_file() and (p.suffix in ('.kicad_sch','.kicad_pcb','.kicad_pro','.kicad_dru','.kicad_mod','.kicad_sym') or p.name.endswith('-lib-table'))}
def test(path,page=None):
    d=path if path.is_dir() else path.parent
    before=digest(d)
    folder=a.out.resolve()
    folder.mkdir(parents=True,exist_ok=True)
    log=folder/(path.stem+".json")
    if log.exists():log.unlink()
    env=dict(os.environ,PCB_GUI_VALIDATE=str(log),PCB_WORKBENCH_CACHE=str(folder/"cache"))
    if page:env["PCB_GUI_PAGE"]=page
    print("Opening",path.stem,flush=True)
    subprocess.run([a.gui,path],check=True,env=env,timeout=235)
    result=json.loads(log.read_bytes())
    print(result,flush=True)
    assert result["passed"] and before==digest(d) and log.with_suffix(".png").stat().st_size>12000
    if (d/"sample.json").is_file():
        expected=json.loads((d/"sample.json").read_text())
        assert result['nets']==expected['nets']
        assert result['tracks']+result['vias']==expected['geometry']-1
        assert result['sheet_index']==expected['sheets']-1
if __name__=="__main__":
    for path in sorted((root/"samples").glob("*/sample.json")):
        if path.parent.name.startswith(a.only):test(path.parent)
    if a.extra:test(a.extra,a.page)
