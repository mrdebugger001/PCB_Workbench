"""Deterministic synthetic inspection and scaling examples, never hardware evidence."""
from pathlib import Path
import uuid, json, sys
def uid(s):
    return str(uuid.uuid5(uuid.NAMESPACE_URL, 'workbench-demo-'+str(s)))
def project(name, n=2, copies=0, segments=1, bench=False):
    base=Path("bench-data" if bench else "fixtures")/name
    base.mkdir(exist_ok=True, parents=True)
    def write(file,data):
        (base/file).write_text(data+'\n',encoding="utf8",newline="\n")
    write(name+'.kicad_pro',json.dumps({"meta":{"filename":name+".kicad_pro","version":1},"board":{},"erc":{},"schematic":{}}))
    root=uid('root')
    effects='(effects (font (size 1.27 1.27)))'
    sym=f'''(symbol "Demo:R" (pin_names (offset 0) (hide yes)) (pin_numbers (hide yes))
    (exclude_from_sim no) (in_bom yes) (on_board yes)
    (property "Reference" "R" (at 0 2.54 0) {effects})
    (property "Value" "R" (at 0 -2.54 0) {effects})
    (symbol "R_0_1" (rectangle (start -2.54 1.016) (end 2.54 -1.016) (stroke (width 0.254) (type default)) (fill (type none))))
    (symbol "R_1_1"
    (pin passive line (at -5.08 0 0) (length 2.54) (name "~" {effects}) (number "1" {effects}))
    (pin passive line (at 5.08 0 180) (length 2.54) (name "~" {effects}) (number "2" {effects}))))'''
    write('demo.kicad_sym','(kicad_symbol_lib (version 20241209) (generator "pcbworkbench") '+sym.replace('Demo:R','R')+')')
    for table,lib in [('sym','demo.kicad_sym'),('fp','demo.pretty')]:
        write(table+'-lib-table','('+table+'_lib_table (version 7) (lib (name "Demo")(type "KiCad")(uri "${KIPRJMOD}/'+lib+'")(options "")(descr "")))')
    (base/'demo.pretty').mkdir(exist_ok=True)
    def pads(i):
        out=''
        for p,x in [(1,-2),(2,2)]:
            net='(net 1 "Net-(R1-Pad2)")' if (i,p) in [(0,2),(1,1)] else ''
            if (i,p)==(0,1): net='(net 2 "unconnected-(R1-Pad1)")'
            if (i,p)==(1,2): net='(net 3 "unconnected-(R2-Pad2)")'
            out+=f'(pad "{p}" thru_hole circle (at {x} 0) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask") {net} (uuid "{uid((i,p))}"))\n'
        return out
    write('demo.pretty/R.kicad_mod',f'(footprint "R" (version 20241229) (generator "pcbnew") (layer "F.Cu") (attr through_hole) {pads(-1)})')
    header=f'(kicad_sch (version 20250114) (generator "eeschema") (uuid "{root}") (paper "A4") (lib_symbols {sym})\n'
    count=n//max(copies,1)
    paths=[f'/{root}/{uid("sheet"+str(j))}' for j in range(copies)] or ['/'+root]
    sch=''
    for i in range(count):
        x,y=50.8+(i%10)*20.32,50.8+(i//10)*10.16
        ref='R?' if name=='unannotated' and i==0 else 'R'+str(i+1)
        inst=''.join(f'(path "{p}" (reference "{ref if j==0 else "R"+str(count*j+i+1)}") (unit 1))' for j,p in enumerate(paths))
        pose='90) (mirror x' if i==0 and copies else '0'
        sch+=f'''(symbol (lib_id "Demo:R") (at {x:.3f} {y:.3f} {pose}) (unit 1) (in_bom yes) (on_board yes) (uuid "{uid(i)}")
        (property "Reference" "{ref}" (at {x:.3f} {y-2.54:.3f} 0) {effects})
        (property "Value" "1k" (at {x:.3f} {y+2.54:.3f} 0) {effects})
        (property "Footprint" "Demo:R" (at {x:.3f} {y:.3f} 0) (effects (font (size 1 1)) (hide yes)))
        (pin "1" (uuid "{uid(('a',i))}")) (pin "2" (uuid "{uid(('b',i))}"))
        (instances (project "{name}" {inst})))\n'''
    if copies:
        write('cell.kicad_sch',header.replace(root,uid("cell"))+sch+')')
        sch=''
        for j,p in enumerate(paths):
            y=30+j*32
            sch+=f'''(sheet (at 40 {y}) (size 40 20) (stroke (width 0) (type default)) (fill (color 0 0 0 0)) (uuid "{p.split('/')[-1]}")
            (property "Sheetname" "Cell{j}" (at 40 {y-2} 0) {effects})
            (property "Sheetfile" "cell.kicad_sch" (at 40 {y+22} 0) {effects})
            (instances (project "{name}" (path "/{root}" (page "{j+2}")))))\n'''
    else:
        sch+=f'(wire (pts (xy 55.88 50.8) (xy 66.04 50.8)) (stroke (width 0) (type default)) (uuid "{uid("wire")}"))\n'
        if name!='violations':
            for x in (45.72,76.2):
                sch+=f'(no_connect (at {x} 50.8) (uuid "{uid(x)}"))\n'
    write(name+'.kicad_sch',header+sch+'(sheet_instances (path "/" (page "1"))))')
    layers='(4 "In1.Cu" power) (6 "In2.Cu" power)' if bench else ''
    board=f'''(kicad_pcb (version 20241229) (generator "pcbnew") (general (thickness 1.6)) (paper "A4")
    (layers (0 "F.Cu" signal) {layers} (2 "B.Cu" signal) (5 "F.SilkS" user "F.Silkscreen") (1 "F.Mask" user) (7 "B.Mask" user) (25 "Edge.Cuts" user))
    (setup (pad_to_mask_clearance 0)) (net 0 "") (net 1 "Net-(R1-Pad2)")
    (net 2 "unconnected-(R1-Pad1)") (net 3 "unconnected-(R2-Pad2)")
    (gr_rect (start 40 40) (end {"290 200" if bench else "90 70"}) (stroke (width 0.1) (type default)) (fill no) (layer "Edge.Cuts") (uuid "{uid("outline")}"))\n'''
    for i in range(n):
        x=50+i%24*10
        y=50+i//24*6
        a=90 if copies and i==0 else 0
        board+=f'''(footprint "Demo:R" (layer "F.Cu") (uuid "{uid(("fp",i))}") (at {x} {y} {a})
        (property "Reference" "R{i+1}" (at 0 -2 {a}) (layer "F.SilkS") {effects})
        (property "Value" "1k" (at 0 2 {a}) (layer "F.SilkS") {effects})
        (path "{paths[i//count]}/{uid(i%count)}") (attr through_hole) {pads(i)})\n'''
    for i in range(segments):
        x1,x2,y,layer=52,58,50,'F.Cu'
        if bench:
            cell,k=divmod(i,10)
            layer=['F.Cu','B.Cu','In1.Cu','In2.Cu'][cell%4]
            y=50+6*((cell//24)%24)+.35*(cell//576)
            x1=52+(cell%24)*10+.6*k
            x2=x1+.6
        board+=f'(segment (start {x1:g} {y:.3f}) (end {x2:g} {y:.3f}) (width 0.25) (layer "{layer}") (net 1) (uuid "{uid(("trace",i))}"))\n'
    if name=='violations':
        board+=f'(segment (start 48 50) (end 55 50) (width 0.25) (layer "F.Cu") (net 1) (uuid "{uid("short")}"))'
    if name=='zone':
        board+=f'(zone (net 1) (net_name "Net-(R1-Pad2)") (layer "F.Cu") (uuid "{uid("zone")}") (hatch edge 0.5) (connect_pads (clearance 0.5)) (min_thickness 0.25) (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts (xy 42 42) (xy 85 42) (xy 85 65) (xy 42 65))))'
    if name=='excluded':
        marker='f4d1f5b0-51fe-48a7-8000-876879aebe8e'
        board+=f'(segment (start 48 50) (end 48 60) (width 0.25) (layer "F.Cu") (net 2) (uuid "{marker}"))'
        excl=f"track_dangling|48000000|60000000|{marker}|00000000-0000-0000-0000-000000000000"
        write(name+'.kicad_pro',json.dumps({"meta":{"filename":name+".kicad_pro","version":3},"board":{"design_settings":{"meta":{"version":2},"drc_exclusions":[[excl,"Synthetic test only"]]}}}))
    write(name+'.kicad_pcb',board+')')
if __name__=='__main__':
    for name in ['pair','violations','unannotated','zone','excluded']:
        project(name)
    project('repeated',4,2)
    if '--bench' in sys.argv:
        project('medium',500,4,5000,True)
        project('stress',2000,4,50000,True)
