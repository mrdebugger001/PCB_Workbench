"""A local host can feed negotiated tool descriptions to an LLM and invoke chosen tools."""
import json, os, pathlib, subprocess, sys, time
root = pathlib.Path(__file__).resolve().parents[1]
binary = "pcbworkbench" + (".exe" if os.name=="nt" else "")
default = root/binary if (root/binary).is_file() else root/"target/release"/binary
exe = sys.argv[1] if __name__=="__main__" and len(sys.argv)>1 else str(default)
base=os.environ.get("WORKBENCH_PROJECTS",str(root/"fixtures"))
out=os.environ.get("WORKBENCH_OUTPUT",str(root/".workbench"))
p = subprocess.Popen([exe,"mcp","--stdio","--root",base,"--out",out],
    stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,encoding="utf8")
seq=0
def request(method, params, notify=False):
    global seq
    seq+=1
    message=dict(jsonrpc="2.0",method=method,params=params)
    if not notify: message["id"]=seq
    print(json.dumps(message),file=p.stdin,flush=True)
    if notify:return
    while True:
        line=p.stdout.readline()
        if not line: raise RuntimeError(f"Server closed, exit {p.poll()}")
        response=json.loads(line)
        if response.get("id")==seq:
            if "error" in response: raise ValueError(response["error"])
            return response["result"]
def call(name,**arguments):
    result=request("tools/call",dict(name=name,arguments=arguments))
    if result.get("isError"):raise ValueError(result)
    return result["structuredContent"]
def initialize():
    hello=request("initialize",dict(protocolVersion="2025-11-25",capabilities={},clientInfo=dict(name="example",version="1")))
    request("notifications/initialized",{},True)
    tools=request("tools/list",{})["tools"]
    print(hello["protocolVersion"],[t["name"] for t in tools])
    assert len(tools)>=13 and all("outputSchema" in t and "inputSchema" in t for t in tools)
    return tools
def main():
    initialize()
    revision=call("open_project",path="pair")["revision"]
    page=call("query_project",path="pair",revision=revision,kind="components",page={"limit":1})
    assert page["data"]["truncated"] and page["data"]["next_offset"]==1
    print(call("get_item",path="pair",id=page["data"]["items"][0]["id"])["data"])
    job=call("run_checks",path="pair",revision=revision,checks=["erc","drc","parity"])
    while job["execution"] in ("queued","running"):
        time.sleep(.1)
        job=call("get_job",job_id=job["data"]["job_id"])
    print(job)
    assert job["assessment"]=="passed"
    print(call("get_report",path=job["data"]["report"])["data"]["checks"])
if __name__=="__main__":
    try: main()
    finally:
        p.stdin.close()
        p.wait(timeout=10)
