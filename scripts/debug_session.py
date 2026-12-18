"""Launch the desktop and a local MCP client for each explicitly opened project."""
import json, os, subprocess, time, argparse
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument('--session', type=Path, required=True)
parser.add_argument('--project', type=Path)
args = parser.parse_args()
session = args.session.resolve()
session.mkdir(parents=True, exist_ok=True)
root = Path(__file__).resolve().parents[1]
# Both desktop previews and MCP snapshots need a writable cache.
os.environ['PCB_WORKBENCH_CACHE'] = str(session / 'cache')
(session / 'cache').mkdir(exist_ok=True)
suffix = '.exe' if os.name == 'nt' else ''
opened = session / 'opened.json'
status = session / 'status.json'
opened.unlink(missing_ok=True)

def save(data):
    temp = status.with_suffix('.tmp')
    temp.write_text(json.dumps(data, indent=2))
    temp.replace(status)

server = None
seq = 0
log = (session / 'engines.log').open('a')
gui = subprocess.Popen([str(root / 'target/release' / ('pcbworkbench-gui' + suffix))] + ([str(args.project.resolve())] if args.project else []),
    env=dict(os.environ, PCB_WORKBENCH_SESSION=str(opened)), stdout=log, stderr=log)
save({'state': 'waiting_for_project', 'gui_pid': gui.pid})

def request(method, params, notify=False):
    global seq
    seq += 1
    pkt = dict(jsonrpc='2.0', method=method, params=params)
    if not notify:
        pkt['id'] = seq
    server.stdin.write(json.dumps(pkt) + '\n')
    server.stdin.flush()
    if notify:
        return
    while True:
        line = server.stdout.readline()
        if not line:
            raise RuntimeError('MCP server stopped')
        reply = json.loads(line)
        if reply.get('id') == seq:
            if 'error' in reply:
                raise RuntimeError(reply['error'])
            return reply['result']

def call(name, **arguments):
    r = request('tools/call', dict(name=name, arguments=arguments))
    if r.get('isError'):
        raise RuntimeError(r)
    return r['structuredContent']

def stop_server():
    global server
    if server:
        server.stdin.close()
        try:
            server.wait(timeout=5)
        except subprocess.TimeoutExpired:
            server.terminate()
            server.wait(timeout=5)
        server = None

last = None
try:
    while gui.poll() is None:
        if not opened.exists():
            time.sleep(.5)
            continue
        selected = json.loads(opened.read_text())
        if selected == last:
            time.sleep(.5)
            continue
        last = selected
        source = Path(selected['source'])
        try:
            stop_server()
            server = subprocess.Popen([str(root/'target/release'/('pcbworkbench'+suffix)),
                'mcp','--stdio','--root',str(source.parent),'--out',str(session/'reports'),
                '--jobs','1'], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log, text=True)
            request('initialize',dict(protocolVersion='2025-11-25',capabilities={},clientInfo=dict(name='workbench-debug-session',version='1')))
            request('notifications/initialized',{},True)
            tools = request('tools/list',{})['tools']
            p = call('open_project',path=str(source))
            job = call('diagnose',path=str(source),revision=p['revision'],profile='strict')
            save(dict(state='checking',source=str(source),revision=p['revision'],mcp_pid=server.pid,tool_count=len(tools)))
            while job['execution'] in ('queued','running'):
                if gui.poll() is not None or json.loads(opened.read_text()) != selected:
                    call('cancel_job',job_id=job['data']['job_id'])
                    break
                time.sleep(.2)
                job = call('get_job',job_id=job['data']['job_id'])
            else:
                save(dict(state='finished',source=str(source),result=job,mcp_pid=server.pid))
        except Exception as exc:
            save(dict(state='error',source=str(source),message=str(exc)))
finally:
    stop_server()
    save(dict(state='closed',gui_exit=gui.poll()))
    log.close()
