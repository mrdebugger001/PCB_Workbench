"""Collect distributed dependency metadata, upstream notices and embedded font licenses."""
import subprocess as sp, hashlib, json, re
from pathlib import Path
def run(*args):
    return sp.check_output(args,encoding='utf8')
host=next(x[6:] for x in run("rustc","-vV").splitlines() if x.startswith("host: "))
meta=json.loads(run('cargo','metadata','--locked','--format-version','1','--filter-platform',host))
tree=run('cargo','tree','--locked','--workspace','--prefix','none','-e','normal,build','--format','{p}')
active={tuple(line.split(' ')[:2]) for line in tree.splitlines()}
body=["# Third-party notices","",f"Resolved Rust dependencies for {host}, including build tools. The application discovers external KiCad and ngspice installations. Neither engine is included in this archive.","","See [collected license texts](docs/licenses.txt). For crates without license files in the published package, the crate link provides upstream licensing and attribution details. Font notices include Hack, Noto Emoji, Ubuntu and emoji-icon-font.","","| Crate | Declared license | Notice IDs |","|---|---|---|"]
texts={}
for pkg in sorted(meta['packages'],key=lambda p:(p['name'],p['version'])):
    n,v=pkg["name"],pkg["version"]
    if not pkg["source"] or (n,'v'+v) not in active:continue
    directory=Path(pkg['manifest_path']).parent
    licenses=[f for f in directory.iterdir() if f.is_file() and f.name.lower().startswith(('license','licence','notice','copying','unlicense','copyright'))]
    if n=='epaint_default_fonts':licenses.extend((directory/'fonts').glob('*.txt'))
    ids=[]
    for f in sorted(licenses):
        raw=f.read_text(encoding='utf8',errors='replace').replace('\r','').strip()
        key=hashlib.sha256(raw.encode()).hexdigest()[:10]
        texts[key]=raw
        ids.append(key)
    if not ids:
        authors=', '.join(re.sub(r'\s*<[^>]+>','',name) for name in pkg['authors'])
        if authors:ids.append(authors)
    body.append(f"| [{n} {v}](https://crates.io/crates/{n}/{v}) | {pkg['license']} | {', '.join(ids) or 'Upstream'} |")
assert len(body)>150
Path('THIRD_PARTY_NOTICES.md').write_text('\n'.join(body)+'\n',encoding='utf8')
Path('docs/licenses.txt').write_text('\n\n'.join(f'---- {i} ----\n{s}' for i,s in sorted(texts.items()))+'\n',encoding='utf8')
print(len(body)-8,"entries,",len(texts),"license texts")
