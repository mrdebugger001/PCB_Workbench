"""Integration tests for diagnostics. All generated files stay in a temporary directory."""
import json, os, shutil, subprocess, tempfile, sys, time
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
EXE=ROOT/'target/release'/('pcbworkbench.exe' if os.name=='nt' else 'pcbworkbench')
with tempfile.TemporaryDirectory() as tmp:
    tmp=Path(tmp)
    shutil.copytree(ROOT/'fixtures',tmp/'fixtures')
    os.environ['PCB_WORKBENCH_CACHE']=str(tmp/'cache')
    def cli(*args, codes=(0,)):
        p=subprocess.run([str(EXE),*map(str,args),'--out',str(tmp/'reports'),'--json'],capture_output=True,text=True,timeout=120)
        r=json.loads(p.stdout)
        assert p.returncode in codes,(p.returncode,r)
        return r
    v=tmp/'fixtures/violations'
    original=cli('check',v,codes=(5,))
    strict=cli('diagnose',v,codes=(5,))
    issues=strict['data']['issues']['items']
    assert any(i['rule']=='hole_clearance' for i in issues),issues
    assert len(issues)>len(original['data']['issues']['items'])
    assert strict['data']['coverage']['drc_ignored']
    explained=cli('explain-issue',strict['data']['report'],'--issue-key',issues[0]['key'],codes=(5,))
    assert explained['data']['issue']['key']==issues[0]['key']
    diff=cli('compare-reports',strict['data']['report'],strict['data']['report'],codes=(5,))
    assert not diff['data']['new'] and not diff['data']['resolved']
    assert len(diff['data']['persistent'])==len(issues)
    blocked=cli('diagnose',tmp/'fixtures/pair',codes=(2,))
    assert blocked['assessment']=='blocked'
    pair=tmp/'fixtures/pair'
    inspect=cli('inspect',pair)
    rows=cli('query',pair,'--kind','components')['data']['items']
    row=next(r for r in rows if r['reference']=='R2')
    spec=json.loads((ROOT/'examples/divider.json').read_text())
    spec.update(revision=inspect['revision'],component_bindings={'R2':row['id']})
    specfile=tmp/'spec.json';specfile.write_text(json.dumps(spec))
    sim=cli('simulate',pair,'--spec',specfile)
    assert sim['data']['scope']=='model_only' and sim['data']['design_verified'] is False
    for ext in ('kicad_sch','kicad_pcb'):
        f=pair/('pair.'+ext);a,b=f.read_text().rsplit('"Value" "1k"',1);f.write_text(a+'"Value" "9k"'+b)
    spec['revision']=cli('inspect',pair)['revision'];specfile.write_text(json.dumps(spec))
    r=cli('simulate',pair,'--spec',specfile,codes=(2,))
    assert r['data']['error']=='model_mismatch',r
    os.environ.update(WORKBENCH_PROJECTS=str(tmp/'fixtures'),WORKBENCH_OUTPUT=str(tmp/'mcp'))
    sys.path.insert(0,str(ROOT/'examples'))
    import client
    try:
        names={t['name'] for t in client.initialize()}
        assert {'diagnose','explain_issue','compare_reports'}<=names
        rev=client.call('open_project',path='violations')['revision']
        r=client.call('diagnose',path='violations',revision=rev,profile='strict')
        while r['execution'] in ('queued','running'):
            time.sleep(.1);r=client.call('get_job',job_id=r['data']['job_id'])
        assert r['assessment']=='violated',r
        assert any(i['rule']=='hole_clearance' for i in r['data']['issues']['items'])
        print('PASS strict diagnostics, coverage, explanations, comparison, model mismatch and MCP')
    finally:
        client.p.stdin.close();client.p.wait(timeout=10)
