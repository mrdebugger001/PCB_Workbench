"""Release measurement on this host. Requires psutil. Run from repository root."""
import sys,os,subprocess as sp,time,statistics,json,platform,shutil,tempfile
from pathlib import Path
import psutil
EXE='.exe' if os.name=='nt' else ''
cli=str(Path('target/release/pcbworkbench'))+EXE
gui=str(Path('target/release/pcbworkbench-gui'))+EXE
out=Path('target/measure')
out.mkdir(parents=True,exist_ok=True)
def record(name,data):
    print(name,data,flush=True)
    (out/(name+'.json')).write_text(json.dumps(data,indent=2))
def mib(n):return round(n/2**20,2)
def run_monitored(cmd,**kwargs):
    t=time.perf_counter()
    with tempfile.TemporaryFile() as f:
        child=sp.Popen(cmd,stdout=f,stderr=sp.PIPE,**kwargs)
        proc=psutil.Process(child.pid)
        high=total=0;engines={};per_project=[]
        while child.poll() is None:
            try:
                own=proc.memory_info().rss
                high=max(high,own)
                children=proc.children(recursive=True)
                amount=own
                for c in children:
                    rss=c.memory_info().rss
                    engines[c.pid]=max(engines.get(c.pid,0),rss)
                    amount+=rss
                total=max(total,amount)
                if len(per_project)<len(engines):per_project.append(mib(own))
            except psutil.Error:pass
            time.sleep(.05)
        stderr=child.stderr.read()
        elapsed=time.perf_counter()-t
        f.seek(0);data=f.read().decode('utf8')
    assert child.returncode==0,(stderr,data[:1200])
    return data,dict(wall_ms=round(elapsed*1e3),peak_mib=mib(high),sum_tree_peak_mib=mib(total),child_peak_mib=list(map(mib,engines.values())),host_samples_mib=per_project)
def window(name,*args):
    f=out/(name+'.readback.json')
    f.unlink(missing_ok=True)
    child=sp.Popen([gui,*args],env=dict(os.environ,PCB_GUI_BENCH=str(f.absolute())))
    p=psutil.Process(child.pid)
    start=time.perf_counter();peak=0;engine=0;total=0
    while not f.exists() and time.perf_counter()-start<100 and child.poll() is None:
        try:
            own=p.memory_info().rss
            peak=max(peak,own)
            kids=sum(c.memory_info().rss for c in p.children(recursive=True))
            engine=max(engine,kids);total=max(total,own+kids)
        except psutil.Error:pass
        time.sleep(.05)
    if not f.exists():
        if child.poll() is None:child.terminate()
        raise RuntimeError(f"No frame for {name}, code {child.poll()}")
    r=json.loads(f.read_text(encoding="utf8"))
    intervals=r.pop("cached_pan_intervals_ms")
    if intervals:r['pan_p95_ms']=round(statistics.quantiles(intervals,n=100,method='inclusive')[94],3)
    time.sleep(1.8)
    r.update(gui_peak_mib=mib(peak),children_peak_mib=mib(engine),tree_peak_mib=mib(total),idle_mib=mib(p.memory_info().rss),idle_cpu_one_core=p.cpu_percent(interval=5))
    record(name,r)
    try:child.wait(timeout=8)
    except sp.TimeoutExpired:child.terminate();child.wait()
def host():
    record('host',dict(os=platform.platform(),cpu=platform.processor(),physical_cores=psutil.cpu_count(logical=False),ram_mib=mib(psutil.virtual_memory().total),
        versions=json.loads(sp.check_output([cli,"doctor","--json"]))["data"],
        fixtures={p:json.loads(sp.check_output([cli,"inspect",p,"--json"]))["revision"] for p in ['fixtures/pair','bench-data/medium','bench-data/stress']}))
    child=sp.Popen([cli,'mcp','--stdio','--root','.'],stdin=sp.PIPE,stdout=sp.PIPE,text=True)
    p=psutil.Process(child.pid)
    time.sleep(1)
    result={'idle_mib':mib(p.memory_info().rss)}
    def send(i,method,params):
        pkt=dict(method=method,jsonrpc="2.0",params=params)
        if i:pkt['id']=i
        print(json.dumps(pkt),file=child.stdin,flush=True)
        if i:
            r=json.loads(child.stdout.readline())
            assert "error" not in r and not r["result"].get("isError"),r
            return r["result"]
    send(1,"initialize",dict(protocolVersion="2025-11-25",capabilities={},clientInfo=dict(name="measurement",version="1")))
    send(None,"notifications/initialized",{})
    for kind,path in [('metadata','bench-data/medium'),('report',next(Path('.workbench').glob('*/report.json')))]:
        ms=[]
        for i in range(2,54):
            t=time.perf_counter()
            send(i,'tools/call',dict(name="query_project" if kind=="metadata" else "get_report",arguments=dict(path=str(path.absolute()) if kind=="report" else path,**(dict(kind='components') if kind=='metadata' else {}))))
            ms.append((time.perf_counter()-t)*1000)
        result[kind+'_p95_ms']=round(statistics.quantiles(ms[1:],n=100)[94],3)
        result[kind+'_first_ms']=round(ms[0],3)
    child.stdin.close();child.wait(timeout=8)
    record('mcp',result)
def batch():
    with tempfile.TemporaryDirectory() as d:
        path=Path(d)
        manifest=path/'manifest.json'
        manifest.write_text(json.dumps([{"path":str(Path("fixtures/pair").absolute())}]*8))
        cmd=[cli,'batch',str(manifest),'--jobs','1','--checks','drc','--out',d]
        data,result=run_monitored(cmd+['--no-cache'])
        rows=[json.loads(s) for s in data.splitlines()]
        assert len(rows)==8 and all(not x['data']['reused'] for x in rows)
        record('batch',result)
        data,result=run_monitored(cmd)
        assert all(json.loads(s)['data']['reused'] for s in data.splitlines())
        record('resumed',result)
        shutil.copytree("fixtures/pair",path/'direct')
        k=json.loads(sp.check_output([cli,"doctor","--json"]))['data']['kicad']['path']
        _,direct=run_monitored([k,'pcb','drc','--format','json','--severity-all','--units','mm','--exit-code-violations','--output',str(path/'direct.json'),str(path/'direct/pair.kicad_pcb')])
        record("direct",direct)
        _,wrapped=run_monitored([cli,"check","fixtures/pair","--checks","drc","--json","--out",d])
        record('wrapped',wrapped)
if __name__=="__main__":
    if "ui" in sys.argv:
        window("empty")
        window("warm")
        window("medium","bench-data/medium/medium.kicad_pcb")
        window("pair","fixtures/pair")
    if "host" in sys.argv:host()
    if "batch" in sys.argv:batch()
