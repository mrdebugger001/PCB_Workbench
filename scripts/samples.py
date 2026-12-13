"""Generate five local-library KiCad test projects. No user projects are imported.
Run from the workspace root. Use --out to generate a fresh set without overwriting edits.
"""
import argparse
import collections
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import uuid
from xml.etree import ElementTree as ET

# name, title, technology, copper layers, channel count, layout columns,
# series elements, shunt elements, sheet rows
DESIGNS = [
    ("01_Twin_RC", "Twin RC", "Two-pole low-pass demonstration", 2, 1, 1,
     ["1k","2k2"], ["C10n","C4n7"], 1),
    ("02_Beacon_8", "Beacon 8", "Independent indicator channels", 4, 8, 2,
     ["680"], ["DGreen"], 4),
    ("03_Octave_DAC", "Octave DAC", "Eight-bit passive R-2R ladder", 4, 1, 1,
     ["20k"]+["10k"]*7, ["R20k"]*8, 1),
    ("04_CellSense_16", "CellSense 16", "BMS analog input emulator / isolated test channels", 6, 16, 2,
     ["10k","1k","100"], ["R10k","C100n","C10n"], 4),
    ("05_Atlas_64", "Atlas 64", "Parallel passive signal conditioning / 64 channels", 8, 64, 4,
     ["4k7","2k2","1k","100"], ["R10k","C47n","C10n","R100k"], 4),
]
def uid(*key):
    return str(uuid.uuid5(uuid.NAMESPACE_URL,"pcb-workbench/samples/"+"/".join(map(str,key))))
def num(x):
    return f"{x:.4f}".rstrip("0").rstrip(".")
def pos(x,y):
    return f"{num(x)} {num(y)}"
def effects(size=1.27,hide=False):
    return f'(effects (font (size {size} {size})) {"(hide yes)" if hide else ""})'
def write(path,txt):
    path.parent.mkdir(parents=True,exist_ok=True)
    path.write_text(txt.strip()+"\n",encoding="utf-8",newline="\n")
LINE='(stroke (width 0.254) (type default)) (fill (type none))'
def symbol(kind):
    body={
        "R":f'(rectangle (start -2.54 1.016) (end 2.54 -1.016) {LINE})',
        "C":''.join(f'(polyline (pts (xy {x} 2.54) (xy {x} -2.54)) {LINE})' for x in ('-0.635','0.635')),
        "TP":f'(circle (center 0 1.27) (radius 1.27) {LINE})',
        "D":f'''(polyline (pts (xy -1.27 1.524) (xy -1.27 -1.524) (xy 1.27 0) (xy -1.27 1.524)) {LINE})
        (polyline (pts (xy 1.27 1.524) (xy 1.27 -1.524)) {LINE})
        (polyline (pts (xy -0.5 1.7) (xy 1 3.2) (xy 0.3 3.2)) {LINE})
        (polyline (pts (xy 0.6 1.7) (xy 2.1 3.2) (xy 1.4 3.2)) {LINE})'''
    }[kind]
    length={"R":"2.54","C":"4.445","D":"3.81","TP":"0"}[kind]
    terminals=[("0 0",90)] if kind=="TP" else [("-5.08 0",0),("5.08 0",180)]
    pins=''
    for i,(p,a) in enumerate(terminals):
        pn=["A","K"][i] if kind=="D" else "~"
        pins+=f'(pin passive line (at {p} {a}) (length {length}) (name "{pn}" {effects()}) (number "{i+1}" {effects()}))\n'
    return f'''(symbol "Lab:{kind}" (pin_names (offset 0) (hide yes)) (pin_numbers (hide yes))
    (exclude_from_sim no) (in_bom yes) (on_board yes)
    (property "Reference" "{kind}" (at 0 2.54 0) {effects()})
    (property "Value" "{kind}" (at 0 -2.54 0) {effects()})
    (symbol "{kind}_0_1" {body}) (symbol "{kind}_1_1" {pins}))'''

def pad(kind,i,ident,net,vertical=False):
    x=(i-1.5)*5.08 if kind!="TP" else 0
    shape="rect" if kind=="D" and i==1 else "circle"
    return f'''(pad "{i}" thru_hole {shape} (at {num(x)} 0 {270 if vertical else 0})
    (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask") {net} (uuid "{ident}"))'''

def kicad():
    return os.environ.get("KICAD_CLI") or shutil.which("kicad-cli") or r"C:\Program Files\KiCad\10.0\bin\kicad-cli.exe"

def generate(design,base):
    name,title,detail,layer_count,channels,cols,series,shunts,rows=design
    out=base/name
    if out.exists():
        raise FileExistsError(f"Choose a fresh --out folder. Existing project at {out}")
    n=len(series)
    dac=name.startswith("03")
    banks=channels//rows
    root=uid(name,"root")
    keys={"R","TP"}|{k[0] for k in shunts}
    syms="\n".join(symbol(k) for k in sorted(keys))
    write(out/(name+'.kicad_pro'),json.dumps({"meta":{"filename":name+".kicad_pro","version":3},
        "board":{},"schematic":{},"erc":{}},indent=2))
    write(out/'Lab.kicad_sym','(kicad_symbol_lib (version 20241209) (generator "pcbworkbench")\n'+syms.replace('"Lab:','"')+')')
    for kind,path in [('sym','Lab.kicad_sym'),('fp','Lab.pretty')]:
        write(out/(kind+'-lib-table'),'('+kind+'_lib_table (version 7) (lib (name "Lab")(type "KiCad")(uri "${KIPRJMOD}/'+path+'")(options "")(descr "Synthetic lab parts")))')
    for kind in sorted(keys):
        pads='\n'.join(pad(kind,i,uid(name,'lib',kind,i),'') for i in range(1,2 if kind=='TP' else 3))
        write(out/'Lab.pretty'/(kind+'.kicad_mod'),f'(footprint "{kind}" (version 20241229) (generator "pcbnew") (layer "F.Cu") (attr through_hole)\n{pads})')
    paths=[f"/{root}/{uid(name,'bank',i)}" for i in range(banks)] if banks>1 else [f"/{root}"]
    def header(sheet,libs):
        return f'''(kicad_sch (version 20250114) (generator "eeschema") (uuid "{sheet}") (paper "A4")
    (title_block (title "{title}") (rev "TEST") (comment 1 "Synthetic inspection fixture only"))
    (lib_symbols {libs})\n'''
    def text(x,y,body,size=1.27):
        return f'(text "{body}" (exclude_from_sim no) (at {pos(x,y)} 0) (effects (font (size {size} {size})) (justify left bottom)) (uuid "{uid(name,body,x,y)}"))\n'
    def wire(x,y,x2,y2):
        return f'(wire (pts (xy {pos(x,y)}) (xy {pos(x2,y2)})) (stroke (width 0) (type default)) (uuid "{uid(name,"wire",x,y,x2,y2)}"))\n'
    def label(x,y,name_):
        return f'(label "{name_}" (at {pos(x,y)} 0) (effects (font (size 1.12 1.12)) (justify left bottom)) (uuid "{uid(name,"label",name_,x,y)}"))\n'
    if banks>1:
        cover=header(root,"")+text(24,25,title,4)+text(24,33,detail,1.8)+text(24,40,f"{layer_count} copper layers    /    {banks} banks    /    {rows} channels per bank    /    TEST ONLY",1.4)
        for bank in range(banks):
            x=25+62*(bank%4); y=54+34*(bank//4); first=bank*rows+1
            title_=f"Bank_{bank+1:02d}"
            cover+=f'''(sheet (at {x} {y}) (size 48 19) (stroke (width 0.3) (type default)) (fill (color 0 0 0 0)) (uuid "{uid(name,'bank',bank)}")
            (property "Sheetname" "{title_}" (at {x+24} {y-2.5} 0) {effects(1.5)})
            (property "Sheetfile" "channel_bank.kicad_sch" (at {x+24} {y+21} 0) {effects(1.05)})
            (instances (project "{name}" (path "/{root}" (page "{bank+2}")))))\n'''
            cover+=text(x+6,y+11,f"CH  {first:02d}   -   {first+rows-1:02d}",1.85)
        write(out/(name+".kicad_sch"),cover+'(sheet_instances (path "/" (page "1"))))')
    parts=[];counts=collections.Counter()
    dx=12.7
    step=25.4 if dac else (50.8 if n<=3 else 40.64)
    x0=88.9 if name.startswith('01') else round((297-n*step)/2/1.27)*1.27
    pitch_x=dx*n+12.7
    for row in range(rows):
        sy=round((38.1+row*40.64 if rows>1 else 83.82),3)
        def part(kind,val,x,y,bx,by,vert=False):
            counts[kind]+=1
            parts.append(dict(kind=kind,number=counts[kind],val=val,x=x,y=y,bx=bx,by=by,vert=vert,row=row))
        part("TP","TERM" if dac else "IN",x0,sy,0,0)
        for j,res in enumerate(series):
            part('R',res,x0+(j+.5)*step,sy,dx*(j+.5),0)
        part("TP","OUT",x0+n*step,sy,n*dx,0)
        if n>=3 and not dac:
            part("TP","SENSE",x0+step,sy,dx,0)
        for j,branch in enumerate(shunts,1):
            part(branch[0],branch[1:],x0+j*step,sy+10.16,dx*j,5.08,True)
            if dac:part("TP",f"BIT{j-1}",x0+j*step,sy+20.32,dx*j,10.16)
        if not dac:part("TP","RET",x0,sy+20.32,0,10.16)
    def ref(c,bank):
        return c["kind"]+str(c["number"]+counts[c["kind"]]*bank)
    sch=header(uid(name,'child') if banks>1 else root,syms)
    sch+=text(x0-5.08,21 if rows>1 else 65,title+"    /    "+("CHANNEL BANK" if banks>1 else "TEST CIRCUIT"),2.1)
    for i,c in enumerate(parts):
        kind=c["kind"];x=c["x"];y=c["y"];vertical=c["vert"]
        angle=270 if vertical else 0
        xy=pos(x,y)
        # Reproduce the real long decimal seen in the TriCore regulators sheet.
        if name.startswith('01') and c['val']=='OUT':xy='190.49999999999997 '+num(y)
        if vertical:tx=x+6.35;ty=y-1.27;vy=y+1.27
        elif kind=="TP":tx=x;ty=y-6.35;vy=y-3.81
        else:tx=x;ty=y-2.54;vy=y+2.54
        pins=''.join(f'(pin "{pin}" (uuid "{uid(name,"pin",i,pin)}"))' for pin in range(1,2 if kind=='TP' else 3))
        instances=''.join(f'(path "{p}" (reference "{ref(c,b)}") (unit 1))' for b,p in enumerate(paths))
        sch+=f'''(symbol (lib_id "Lab:{kind}") (at {xy} {angle}) (unit 1) (in_bom yes) (on_board yes) (uuid "{uid(name,"item",i)}")
    (property "Reference" "{ref(c,0)}" (at {pos(tx,ty)} 0) {effects()})
    (property "Value" "{c['val']}" (at {pos(tx,vy)} 0) {effects()})
    (property "Footprint" "Lab:{kind}" (at {pos(x,y)} 0) {effects(1,True)})
    {pins} (instances (project "{name}" {instances})))\n'''
    for row in range(rows):
        y=round((38.1+row*40.64 if rows>1 else 83.82),3)
        for j in range(n):
            left=x0+j*step;right=left+step
            sch+=wire(left,y,left+step/2-5.08,y)+wire(left+step/2+5.08,y,right,y)
            sch+=wire(right,y,right,y+5.08)+wire(right,y+15.24,right,y+20.32)
            if not dac:sch+=wire(left,y+20.32,right,y+20.32)
            if j<n-1:
                for h in ([y] if dac else [y,y+20.32]):
                    sch+=f'(junction (at {pos(right,h)}) (diameter 0) (color 0 0 0 0) (uuid "{uid(name,"junction",row,j,h)}"))\n'
        if not dac:
            sch+=label(x0+5.08,y,f"IN{row+1}")+label(x0+5.08,y+20.32,f"RET{row+1}")
            sch+=label(x0+n*step-10.16,y,f"OUT{row+1}")
    if banks==1:sch+='(sheet_instances (path "/" (page "1")))'
    write(out/("channel_bank.kicad_sch" if banks>1 else name+".kicad_sch"),sch+')')
    # Use engine-generated net codes, including sheet instance names.
    with tempfile.TemporaryDirectory() as tmp:
        netlist=Path(tmp)/'reference.xml'
        subprocess.run([kicad(),'sch','export','netlist','--format','kicadxml','--output',str(netlist),str(out/(name+'.kicad_sch'))],check=True,timeout=90)
        nets=ET.parse(netlist).getroot().find("nets")
    assignments={}
    netdefs='(net 0 "")\n'
    for net in nets:
        code=net.attrib['code'];netname=net.attrib['name']
        if len(net)<2:raise ValueError((name,netname,[node.attrib for node in net]))
        netdefs+=f'(net {code} "{netname}")\n'
        for node in net:
            assignments[node.attrib['ref'],int(node.attrib['pin'])]=(code,netname)
    copper=["F.Cu"]+[f"In{i}.Cu" for i in range(1,layer_count-1)]+["B.Cu"]
    layers=' '.join(f'({0 if k==0 else 2 if k==len(copper)-1 else 2+2*k} "{l}" signal)' for k,l in enumerate(copper))
    w=(cols-1)*pitch_x+dx*n+12.7;h=15.24*(channels//cols)+7.62
    ox=round((297-w)/2,2);oy=round((210-h)/2,2)
    board=f'''(kicad_pcb (version 20241229) (generator "pcbnew") (general (thickness 1.6)) (paper "A4")
    (layers {layers} (5 "F.SilkS" user "F.Silkscreen") (1 "F.Mask" user) (7 "B.Mask" user) (25 "Edge.Cuts" user))
    (setup (pad_to_mask_clearance 0)) {netdefs}
    (gr_rect (start {pos(ox,oy)}) (end {pos(ox+w,oy+h)}) (stroke (width 0.1) (type default)) (fill no) (layer "Edge.Cuts") (uuid "{uid(name,'outline')}"))
    (gr_text "{title.upper()}   /   {layer_count}L" (at {pos(ox+w/2,oy+2.2)}) (layer "F.SilkS") (uuid "{uid(name,'legend')}") (effects (font (size 1.05 1.05) (thickness 0.18))))\n'''
    routes=[]
    def segment(a,b,layer,net):
        routes.append(f'(segment (start {pos(*a)}) (end {pos(*b)}) (width 0.28) (layer "{layer}") (net {net}) (uuid "{uid(name,"track",len(routes))}"))')
    def base_xy(ch):
        return ox+6.35+(ch%cols)*pitch_x,oy+7.62+(ch//cols)*15.24
    for bank,path in enumerate(paths):
        for i,c in enumerate(parts):
            ch=bank*rows+c["row"];xx,yy=base_xy(ch)
            k=c["kind"];r=ref(c,bank);a=270 if c['vert'] else 0
            pads=[]
            for pin in range(1,2 if k=='TP' else 3):
                code,net=assignments[r,pin]
                pads.append(pad(k,pin,uid(name,r,pin),f'(net {code} "{net}")',c['vert']))
            offset='0 1.7' if k=='TP' and c['by']>0 else ('0 -2.3' if c['vert'] else '0 -1.7')
            board+=f'''(footprint "Lab:{k}" (layer "F.Cu") (uuid "{uid(name,'fp',r)}") (at {pos(xx+c["bx"],yy+c["by"])} {a})
    (property "Reference" "{r}" (at {offset} 0) (layer "F.SilkS") (effects (font (size 0.84 0.84) (thickness 0.13))))
    (property "Value" "{c['val']}" (at 0 1.7 0) (layer "F.SilkS") {effects(0.8,True)})
    (path "{path}/{uid(name,'item',i)}") (attr through_hole) {''.join(pads)})\n'''
    for ch in range(channels):
        bank,row=divmod(ch,rows)
        xx,yy=base_xy(ch)
        top=[c for c in parts if c['row']==row and c['kind']=="R" and not c['vert']]
        branch=[c for c in parts if c['row']==row and c['vert']]
        for j,c in enumerate(top):
            x=xx+dx*j
            a,b=(assignments[ref(c,bank),pin][0] for pin in (1,2))
            segment((x,yy),(x+3.81,yy),"F.Cu",a)
            segment((x+8.89,yy),(x+dx,yy),"F.Cu",b)
            segment((x+dx,yy),(x+dx,yy+2.54),"F.Cu",b)
            assert assignments[ref(branch[j],bank),1][0]==b
            ret=assignments[ref(branch[j],bank),2][0]
            layer=copper[1+(ch+j)%(layer_count-1)] if dac else copper[1+ch%(layer_count-1)]
            if dac:
                segment((x+dx,yy+7.62),(x+dx,yy+10.16),layer,ret)
            else:
                via=(x+dx,yy+10.16)
                segment((x+dx,yy+7.62),via,"F.Cu",ret)
                routes.append(f'(via (at {pos(*via)}) (size 0.9) (drill 0.4) (layers "F.Cu" "B.Cu") (net {ret}) (uuid "{uid(name,"via",ch,j)}"))')
                segment((x,yy+10.16),via,layer,ret)
    write(out/(name+'.kicad_pcb'),board+'\n'.join(routes)+')')
    if name=="01_Twin_RC":write(out/"filter.cir",'* Twin RC ideal example\nV1 in 0 5\nR1 in mid 1000\nC1 mid 0 1e-8\nR2 mid out 2200\nC2 out 0 4.7e-9\n')
    info=dict(name=name,title=title,description=detail,copper=copper,channels=channels,
              sheets=banks+1 if banks>1 else 1,components=len(parts)*banks,
              nets=len(nets),geometry=len(routes)+1,first_ref=ref(parts[0],0),last_ref=ref(parts[-1],banks-1))
    write(out/'sample.json',json.dumps(info,indent=2))
    print(name,info['components'],len(nets),len(routes),flush=True)
if __name__=='__main__':
    ap=argparse.ArgumentParser()
    ap.add_argument('--out',type=Path,default=Path('samples'))
    args=ap.parse_args()
    for design in DESIGNS:generate(design,args.out)
