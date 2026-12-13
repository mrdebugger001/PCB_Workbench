"""A bounded Ollama tool loop. Only sends generated sample metadata to loopback.
The model selects actions and a net. The host binds paths, IDs, revisions and job polling.
"""
import json, os, time, urllib.request, sys, hashlib
from pathlib import Path
root=Path(__file__).resolve().parents[1]
os.environ["WORKBENCH_PROJECTS"]=str(root/"samples")
out=root/".workbench"/"agent"
out.mkdir(exist_ok=True,parents=True)
os.environ["WORKBENCH_OUTPUT"]=str(out)
import client

def finish(r):
    deadline=time.monotonic()+240
    while r["execution"] in ("queued","running"):
        if time.monotonic()>deadline:raise TimeoutError(r)
        time.sleep(.2)
        r=client.call("get_job",job_id=r["data"]["job_id"])
    return r

def ollama(endpoint,payload=None):
    data=json.dumps(payload).encode() if payload is not None else None
    req=urllib.request.Request("http://127.0.0.1:11434/api/"+endpoint,data,{"Content-Type":"application/json"})
    with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(req,timeout=300) as f:return json.load(f)
def choose(model,tools,actions,state,names):
    # A single compact choice avoids asking a small reasoning model to repeat
    # long machine identifiers. Each letter maps to one validated invocation.
    choices={}
    for action in actions:
        for net in names[:6] if action=="trace_net" else [names[0]]:
            choices[chr(65+len(choices))]=(action,net)
    labels={k:action+(" "+net if action=="trace_net" else "") for k,(action,net) in choices.items()}
    prompt=("Choose the next tool to review this board, inspect a net, check it and export a BOM. "
            +"\nObserved: "+json.dumps(state)+"\nTools: "+json.dumps({k:tools[k] for k in actions})+
            "\nActions: "+json.dumps(labels)+"\nRespond with one action letter.\nAnswer: ")
    result=ollama("generate",dict(model=model,stream=False,raw=True,prompt=prompt,format={"type":"string","enum":list(choices)},
            options=dict(temperature=0,num_predict=8,num_ctx=2048),keep_alive="3m"))
    letter=json.loads(result["response"])
    return choices[letter]
def model_run(tools,dirs):
    model=os.environ.get("OLLAMA_MODEL") or ollama("tags")["models"][0]["name"]
    print("Local model",model,flush=True)
    for path in dirs:
        pre=client.call("open_project",path=path.name)
        args=dict(path=path.name,revision=pre["revision"])
        state=dict(name=path.name,counts=pre["data"]["counts"],layers=pre["data"]["copper_layers"])
        names=[v["name"] for v in client.call("query_project",**args,kind="board_nets",page={"limit":12})["data"]["items"] if v["name"]]
        todo=["trace_net","run_checks","export_artifact"]
        history=[]
        while todo:
            action,net=choose(model,tools,todo,state,names)
            opts={"trace_net":dict(net=net,page=dict(limit=1)),"run_checks":dict(checks=["erc","drc","parity"]),"export_artifact":dict(export={"kind":"bom"})}[action]
            result=finish(client.call(action,**args,**opts))
            assert result["execution"]=="completed" and result["freshness"]=="current",result
            data=result["data"]
            if action=="trace_net":summary={k:data[k] for k in ["net","length_mm","pads","vias"]}
            elif action=="run_checks":
                assert result["assessment"]=="passed",result
                summary=data["checks"]
            else:
                assert data["artifacts"],data
                summary="BOM exported"
            history.append(dict(tool=action,parameters=opts,summary=summary,report=data.get("report")))
            print(path.name,action,summary,flush=True)
            todo.remove(action)
            state[action]=summary
        (out/(path.name+"-ollama.json")).write_text(json.dumps(dict(model=model,revision=args["revision"],steps=history),indent=2))

def digest(d):
    return {f:hashlib.sha256(f.read_bytes()).digest() for f in d.rglob("*") if f.is_file()}
def exercise(d):
    path=d.name
    expected=json.loads((d/"sample.json").read_text())
    pre=client.call("open_project",path=path)
    args=dict(path=path,revision=pre["revision"])
    result=pre["data"]
    assert sorted(result["copper_layers"])==sorted(expected["copper"]),result
    for k in ["components","geometry","sheets"]:assert result["counts"][k]==expected[k],result
    def query(kind,**page):return client.call("query_project",**args,kind=kind,page=page)["data"]
    rows=[]
    while True:
        page=query("components",limit=53,offset=len(rows),fields=["id","reference"])
        rows.extend(page["items"])
        if not page["truncated"]:break
        assert page["next_offset"]==len(rows)
    assert len({i["id"] for i in rows})==expected["components"]
    assert len({i["reference"] for i in rows})==len(rows)
    assert client.call("get_item",**args,id=rows[-1]["id"])["data"]["reference"]==rows[-1]["reference"]
    try:client.call("query_project",path=path,revision="old",kind="pads")
    except ValueError as e:assert "stale_revision" in str(e)
    else:raise AssertionError("stale request accepted")
    pads=query("pads",limit=2)["items"]
    delta=client.call("measure",**args,**{"from":pads[0]["id"],"to":pads[1]["id"]})["data"]
    assert delta["distance_mm"]>0
    trace=client.call("trace_net",**args,net=pads[0]["board_net"])["data"]
    assert trace["pads"]>=2 and trace["length_mm"]>0
    assert query("nets",limit=1)["total"]==expected["nets"]
    check=finish(client.call("run_checks",**args,checks=["erc","drc","parity"]))
    assert check["assessment"]=="passed" and check["freshness"]=="current",check
    saved=client.call("get_report",path=check["data"]["report"])
    assert saved["assessment"]=="passed" and saved["freshness"]=="current",saved
    exports=[]
    for kind in ("bom","netlist","schematic","board"):
        exp=finish(client.call("export_artifact",**args,export={"kind":kind}))
        assert exp["execution"]=="completed" and exp["data"]["artifacts"],exp
        exports.append(exp["data"]["report"])
    if path.startswith("01_"):
        spec=dict(revision=args["revision"],deck="filter.cir",analysis=dict(kind="op"),pin_map=dict(V1=["in","0"],R1=["in","mid"],C1=["mid","0"],R2=["mid","out"],C2=["out","0"]),parameters={},observe=["out"],expected_last_v={"out":[4.999,5.001]})
        sim=finish(client.call("simulate",path=path,spec=spec))
        assert sim["assessment"]=="passed",sim
        print("Simulation",sim["data"]["measurements"],flush=True)
        def candidate(*additions):return finish(client.call("review_candidate",path=path,plan=dict(revision=args["revision"],additions=additions)))
        good=candidate(dict(op="text",at_nm=[137000000,96600000],layer="F.SilkS",text="TEST"))
        assert good["assessment"]=="passed" and good["data"]["source_unchanged"],good
        assert client.call("get_report",path=good["data"]["report"])["freshness"]=="current"
        bad=candidate(dict(op="segment",start_nm=[135800000,101190000],end_nm=[148500000,101190000],width_nm=280000,layer="F.Cu",net="/IN1"),
                      dict(op="via",at_nm=[148500000,101190000],size_nm=900000,drill_nm=400000,net="/IN1"))
        assert bad["execution"]=="completed" and bad["assessment"]!="passed" and bad["data"]["issues"]["total"]>0,bad
        invalid=candidate(dict(op="via",at_nm=[0,0],size_nm=100000,drill_nm=200000,net="/IN1"))
        assert invalid["execution"]=="failed" and invalid["data"]["error"]=="invalid_request",invalid
        print("Candidate tests",good["assessment"],bad["assessment"],invalid["execution"],flush=True)
    (out/(path+".json")).write_text(json.dumps(dict(project=path,revision=pre["revision"],checks=saved["data"]["checks"],exports=exports,measurement=delta,trace=trace),indent=2))
    print(path,len(rows),len(exports),"exports, MCP passed",flush=True)
if __name__=="__main__":
    try:
        tools={t["name"]:t["description"] for t in client.initialize()}
        dirs=sorted(f.parent for f in (root/"samples").glob("*/sample.json") if len(sys.argv)<3 or f.parent.name.startswith(sys.argv[2]))
        assert dirs
        before=digest(root/"samples")
        if "--ollama" in sys.argv:model_run(tools,dirs)
        else:
            for d in dirs:exercise(d)
        assert before==digest(root/"samples")
        print("Sample hashes unchanged")
    finally:
        client.p.stdin.close()
        client.p.wait(timeout=10)
