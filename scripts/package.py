"""Build a new portable directory and archive. Existing releases are retained."""
import hashlib,json,shutil,zipfile
from pathlib import Path
root=Path(__file__).resolve().parents[1]
name="PCB-Workbench-0.1.0-windows-x64"
folder=root/"dist"/name
archive=folder.parent/(name+".zip")
if folder.exists() or archive.exists():
    raise SystemExit("Release exists. Move it to a backup location before repackaging.")
folder.mkdir(parents=True)
for f in ["pcbworkbench.exe","pcbworkbench-gui.exe"]:
    shutil.copy2(root/"target/release"/f,folder/f)
for f in ["README.md","THIRD_PARTY_NOTICES.md"]:
    shutil.copy2(root/f,folder/f)
for d in ["docs","examples","fixtures","samples"]:
    shutil.copytree(root/d,folder/d,ignore=shutil.ignore_patterns("__pycache__","*.log","*.lck","*.kicad_prl",".workbench","*-backups"))
config=json.loads((folder/"examples/mcp.json").read_text(encoding="utf8"))
cfg=config["mcpServers"]["pcbworkbench"]
cfg["command"]=str(folder/"pcbworkbench.exe")
cfg["args"]=["mcp","--stdio","--root",str(folder/"samples"),"--out",str(folder/".workbench")]
cfg.pop("env",None)
(folder/"examples/mcp.json").write_text(json.dumps(config,indent=2)+"\n",encoding="utf8")
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
files=sorted(f for f in folder.rglob("*") if f.is_file())
(folder/"SHA256SUMS.txt").write_text("".join(sha(f)+"  "+f.relative_to(folder).as_posix()+"\n" for f in files),encoding="utf8")
shutil.make_archive(str(folder),"zip",root_dir=folder.parent,base_dir=folder.name)
with zipfile.ZipFile(archive) as z:assert z.testzip() is None
archive.with_suffix(".zip.sha256").write_text(sha(archive)+"  "+archive.name+"\n",encoding="ascii")
print(archive,archive.stat().st_size,sha(archive))
