"""Real release and KiCad 10.x boundary checks. Requires psutil and generated fixtures."""
from smoke import cli,bin,digest
import json,os,subprocess,shutil,tempfile,time,psutil
from pathlib import Path
def slow_case(root,cancel=False):
    name="stop" if cancel else "edit"
    src=root/name
    shutil.copytree("fixtures/pair",src)
    out=root/"out"
    p=subprocess.Popen([bin,"check",src,"--checks","drc","--json","--out",out,"--job-id",name],stdout=subprocess.PIPE)
    proc=psutil.Process(p.pid)
    start=time.monotonic()
    try:
        while time.monotonic()-start<20:
            # Short-lived capability probes can disappear between enumeration and cmdline().
            engines=[]
            for child in proc.children(recursive=True):
                try:
                    if "drc" in child.cmdline() and "--help" not in child.cmdline():engines.append(child)
                except psutil.NoSuchProcess:
                    continue
            if engines:break
            time.sleep(.025)
        assert engines,"no KiCad DRC process"
        assert cli("get-job",name,"--out",out,expect=(2,0))["execution"]=="running"
        t=time.perf_counter()
        if cancel:
            cli("cancel-job",name,"--out",out,expect=(2,0))
        else:
            (src/"pair.kicad_dru").write_text("(version 1)\n")
        result=json.loads(p.communicate(timeout=120)[0])
        elapsed=time.perf_counter()-t
        assert all(not e.is_running() for e in engines)
        if cancel:
            print('KiCad cancellation and cleanup seconds',elapsed,flush=True)
            assert elapsed<2 and result['execution']=="cancelled",result
            assert cli("get-job",name,"--out",out,expect=(2,))['execution']=="cancelled"
        else:
            assert result['freshness']=="stale" and result['execution']=="completed",result
            assert cli("report",result['data']['report'],expect=(2,))['freshness']=="stale"
    finally:
        if p.poll() is None:p.terminate();p.wait()
def run():
    before=digest("fixtures")
    p='fixtures/pair'
    bad=cli("check",p,env=dict(os.environ,KICAD_CLI=str(Path('target/missing/kicad-cli'))),expect=(2,))
    assert bad["data"]["error"]=="missing_engine"
    if "error" in cli("doctor")["data"]["kicad"]:
        print("SKIP missing KiCad");return
    with tempfile.TemporaryDirectory() as directory:
        root=Path(directory)
        slow_case(root,True)
        slow_case(root)
        timeout=cli("check",p,"--timeout","1","--checks","drc",expect=(2,))
        assert timeout["execution"]=="timed_out",timeout
        lone=root/"lone";shutil.copytree(p,lone);(lone/"pair.kicad_sch").unlink()
        assert cli("check",lone,"--checks","parity",expect=(2,))['assessment']=='blocked'
        (lone/"demo.pretty/R.kicad_mod").unlink()
        assert cli("check",lone,"--checks","drc",expect=(2,))['data']['error']=="missing_dependency"
        invalid=cli("export",p,"--kind","unknown",expect=(2,))
        assert invalid['assessment']=='unsupported'
        assert cli("inspect",p,"--revision","old",expect=(2,))['data']['error']=='stale_revision'
        invalid=cli("check","fixtures/excluded","--checks","drc")
        exc=invalid['data']['issues']['items'][0]
        assert exc['severity']=='exclusion' and exc['original_severity']=='warning' and exc['exclusion_comment']=='Synthetic test only',exc
        for page,ref in ((2,"R1"),(3,"R3")):
            r=cli("export","fixtures/repeated","--kind","schematic","--page",str(page))
            svg=next((Path(r['data']['report']).parent/'sheet').glob("*.svg")).read_text(encoding="utf8")
            assert f"<desc>{ref}</desc>" in svg and "50.8000 45.7200" in svg
        r=cli("export","fixtures/repeated","--kind","board")
        svg=(Path(r['data']['report']).parent/'board.svg').read_text(encoding="utf8")
        assert 'cx="50.0000" cy="52.0000"' in svg
        r=cli("check","fixtures/repeated","--checks","erc",expect=(5,))
        pos=r['data']['issues']['items'][0]['items'][0]['pos']
        assert pos=={"x":50.8,"y":45.72}
        assert before==digest("fixtures")
    print("PASS stale, cancellation, missing inputs, exclusions, mapping and source identity")
if __name__=='__main__':run()
