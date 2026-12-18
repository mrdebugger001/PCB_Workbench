use super::*;
use layout::{OBJECTS, TOOLS, Tool, color};
use std::path::Path;
pub fn samples() -> Vec<PathBuf> {
    let Ok(exe) = std::env::current_exe() else {
        return vec![];
    };
    for root in exe.ancestors().skip(1).take(3) {
        if let Ok(dir) = std::fs::read_dir(root.join("samples")) {
            let mut list: Vec<_> = dir
                .flatten()
                .map(|d| d.path())
                .filter(|f| f.join("sample.json").is_file())
                .collect();
            list.sort();
            return list;
        }
    }
    vec![]
}
pub fn sample_name(path: &Path) -> String {
    let name = path.file_name().unwrap().to_string_lossy();
    let layers = match name.split('_').next() {
        Some("01") => 2,
        Some("02" | "03") => 4,
        Some("04") => 6,
        _ => 8,
    };
    format!(
        "{}    •    {layers} layers",
        name.split_once('_')
            .map_or(name.as_ref(), |(_, b)| b)
            .replace('_', " ")
    )
}
fn compact(ui: &mut Ui) {
    ui.spacing_mut().interact_size.y = 21.;
    ui.spacing_mut().button_padding = vec2(6., 3.);
    ui.spacing_mut().item_spacing = vec2(5., 3.);
}
fn action(ui: &mut Ui, name: &str, ok: bool) -> bool {
    if ui.add_enabled(ok, Button::new(name)).clicked() {
        ui.close();
        true
    } else {
        false
    }
}
impl App {
    pub fn fit_view(&mut self) {
        if self.is_layout() {
            self.layout.fit = true
        } else {
            self.canvas.fit = true
        }
    }
    pub fn zoom_view(&mut self, v: f32) {
        if self.is_layout() {
            self.layout.zoom = (self.layout.zoom * v).clamp(0.01, 1500.)
        } else {
            self.canvas.zoom(v)
        }
    }
    fn review_copy(&mut self) {
        if let Some(p) = &self.p
            && let Some(out) = rfd::FileDialog::new()
                .set_title("Save a separate project copy and check report")
                .pick_folder()
        {
            self.start(Task::Review(
                Proposal {
                    revision: p.revision.clone(),
                    additions: self.layout.additions.clone(),
                },
                out,
            ))
        }
    }
    fn simulation(&mut self) {
        if let Some(spec) = rfd::FileDialog::new()
            .add_filter("Simulation", &["json"])
            .pick_file()
            && let Some(out) = rfd::FileDialog::new().pick_folder()
        {
            self.start(Task::Simulation(spec, out))
        }
    }
    fn search_items(&mut self, i: usize) {
        self.left = true;
        self.layout.props = false;
        self.section = i;
        self.search.clear();
        self.focus_search = true;
    }
    pub fn left_tabs(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.layout.props, false, "Navigator");
            ui.selectable_value(&mut self.layout.props, true, "Properties");
        });
    }
    pub fn command_list(&mut self, ui: &mut Ui, ready: bool) {
        let field = ui.add(
            TextEdit::singleline(&mut self.command)
                .desired_width(f32::INFINITY)
                .hint_text("Filter commands"),
        );
        field.request_focus();
        let mut enter = ui.input(|i| i.key_pressed(Key::Enter));
        let board = self.p.as_ref().is_some_and(|p| p.pcb.is_some());
        for (i, title) in [
            "Open project    Ctrl+O",
            "Search design    Ctrl+F",
            "Fit drawing    F",
            "Run checks",
            "Simulate from JSON",
            "Clear cache",
            "Layout",
            "Measure distance",
            "Highlight a board net",
            "Review candidate copy",
            "Help",
        ]
        .iter()
        .enumerate()
        {
            let ok = match i {
                0 | 10 => true,
                5 => self.busy.is_none(),
                6..=8 => board,
                9 => ready && !self.layout.additions.is_empty(),
                _ => ready,
            };
            if !title.to_lowercase().contains(&self.command.to_lowercase()) {
                continue;
            }
            if ui.add_enabled(ok, Button::new(*title)).clicked() || (enter && ok) {
                enter = false;
                self.command.clear();
                self.palette = false;
                match i {
                    0 => self.pick(),
                    1 => self.search_items(if self.board { 2 } else { 1 }),
                    2 => self.fit_view(),
                    3 => self.start(Task::Checks),
                    4 => self.simulation(),
                    5 => {
                        self.status = match trim_cache(true) {
                            Ok(_) => "Cache cleared".into(),
                            Err(e) => e.to_string(),
                        };
                        self.bottom = true;
                    }
                    6 => self.open_layout(),
                    7 => self.tool(Tool::Measure),
                    8 => {
                        self.open_layout();
                        self.layout.panel = 2;
                        self.chat.open = false;
                        self.right = true
                    }
                    9 => self.review_copy(),
                    _ => self.help = true,
                }
            }
        }
    }
    pub fn menus(&mut self, ctx: &Context, ready: bool) {
        let p = self.p.clone();
        let board = p.as_ref().is_some_and(|p| p.pcb.is_some());
        let sch = p.as_ref().is_some_and(|p| p.sch.is_some());
        let idle = self.busy.is_none();
        let native = self.is_layout();
        if !ctx.wants_keyboard_input() && !self.palette {
            let key = |m, k| ctx.input_mut(|i| i.consume_key(m, k));
            if key(Modifiers::NONE, Key::F) {
                self.fit_view()
            }
            if key(Modifiers::NONE, Key::F1) {
                self.help = true
            }
            if ready && key(Modifiers::NONE, Key::F8) {
                self.start(Task::Checks)
            }
            if native {
                for (k, t) in [
                    (Key::M, Tool::Measure),
                    (Key::X, Tool::Track),
                    (Key::V, Tool::Via),
                ] {
                    if key(Modifiers::NONE, k) {
                        self.tool(t)
                    }
                }
                if key(Modifiers::COMMAND, Key::Z) {
                    self.layout.undo(false)
                }
                if key(Modifiers::COMMAND, Key::Y) {
                    self.layout.undo(true)
                }
                if key(Modifiers::NONE, Key::G) {
                    self.layout.dots = !self.layout.dots
                }
                if key(Modifiers::NONE, Key::Home) {
                    self.fit_view()
                }
            }
        }
        TopBottomPanel::top("main_menu").show(ctx,|ui|{
            compact(ui);
            MenuBar::new().ui(ui,|ui|{
                ui.menu_button("File",|ui|{
                    if action(ui,"Open file…      Ctrl+O",idle){self.pick()}
                    if action(ui,"Open folder…",idle)&&let Some(path)=rfd::FileDialog::new().pick_folder(){self.start(Task::Open(path))}
                    ui.menu_button("Sample projects",|ui|{
                        for f in self.samples.clone(){if action(ui,&sample_name(&f),idle){self.start(Task::Open(f))}}
                        if self.samples.is_empty(){ui.weak("No bundled samples found");}
                    });
                    if action(ui,"Reload saved files",idle&&p.is_some()){self.start(Task::Open(p.as_ref().unwrap().source.clone()))}
                    if action(ui,"Save and check candidate…",ready&&!self.layout.additions.is_empty()){self.review_copy()}
                    ui.add_enabled_ui(ready,|ui|ui.menu_button("Export",|ui|self.actions(ui)));
                    if action(ui,"Open in KiCad",p.is_some()){self.editor()}
                    if action(ui,"Exit",true){ctx.send_viewport_cmd(ViewportCommand::Close)}
                });
                ui.menu_button("Edit",|ui|{
                    if action(ui,"Undo addition    Ctrl+Z",!self.layout.additions.is_empty()){self.layout.undo(false)}
                    if action(ui,"Redo addition    Ctrl+Y",!self.layout.redo.is_empty()){self.layout.undo(true)}
                    ui.separator();
                    if action(ui,"Find item    Ctrl+F",p.is_some()){self.search_items(if self.board{2}else{1})}
                    if action(ui,"Copy selected JSON",self.sel.is_some()){ctx.copy_text(self.sel.as_ref().unwrap().to_string())}
                    if action(ui,"Copy staged changes as JSON",!self.layout.additions.is_empty()){
                        ctx.copy_text(serde_json::to_string_pretty(&Proposal{revision:p.as_ref().unwrap().revision.clone(),additions:self.layout.additions.clone()}).unwrap())
                    }
                    if action(ui,"Clear selection",p.is_some()){self.sel=None;self.canvas.mark=None}
                });
                ui.menu_button("View",|ui|{
                    if action(ui,"Schematic",sch){self.preview(false,self.sheet)}
                    if action(ui,"Interactive layout",board){self.open_layout()}
                    if action(ui,"KiCad layer plot",board){self.preview(true,self.sheet)}
                    if action(ui,"Fit drawing    F",p.is_some()){self.fit_view()}
                    if action(ui,"Zoom in",p.is_some()){self.zoom_view(1.3)}
                    if action(ui,"Zoom out",p.is_some()){self.zoom_view(1./1.3)}
                    if action(ui,"Bookmark viewport",native){self.layout.saved=Some((self.layout.center,self.layout.zoom))}
                    if action(ui,"Recall viewport",native&&self.layout.saved.is_some())&&let Some((c,z))=self.layout.saved{self.layout.center=c;self.layout.zoom=z;self.layout.fit=false}
                    ui.separator();
                    ui.checkbox(&mut self.left,"Navigator / Properties");let mut inspector=self.right && !self.chat.open;
                    if ui.checkbox(&mut inspector,"Inspector / Appearance").changed(){self.chat.open=false;self.right=inspector;}
                    ui.checkbox(&mut self.chat.open,"Agent    Ctrl+J");ui.checkbox(&mut self.bottom,"Problems and logs");
                });
                ui.menu_button("Place",|ui|{
                    for (t,name) in [(Tool::Text,"Label"),(Tool::Line,"Graphic line"),(Tool::Box,"Rectangle"),(Tool::Via,"Through via   V"),(Tool::Origin,"Local origin")]{if action(ui,name,board){self.tool(t)}}
                    if action(ui,"Footprints in KiCad…",board){self.open_layout();self.editor()}
                });
                ui.menu_button("Route",|ui|{
                    if action(ui,"Straight tracks    X",board){self.tool(Tool::Track)}
                    if action(ui,"Through via    V",board){self.tool(Tool::Via)}
                    if action(ui,"Choose net…",board){self.open_layout();self.layout.panel=2;self.chat.open=false;self.right=true;}
                    if action(ui,"Finish chain    Esc",native){self.tool(Tool::Select)}
                    if action(ui,"Review staged routes…",ready&&!self.layout.additions.is_empty()){self.review_copy()}
                    if action(ui,"Interactive router in KiCad…",board){self.open_layout();self.editor()}
                });
                ui.menu_button("Inspect",|ui|{
                    if action(ui,"Focus selected object",native&&self.sel.as_ref().and_then(position).is_some())&&let Some(point)=self.sel.as_ref().and_then(position){self.layout.center=point;self.layout.zoom=self.layout.zoom.max(30.);self.layout.fit=false}
                    ui.checkbox(&mut self.strict_checks, "Strict checks, review and checked export")
                        .on_hover_text("Refill zones and report all track errors. Ignored rules and exclusions block clearance.");
                    if action(ui,"Run checks    F8",ready){self.start(Task::Checks)}
                    if action(ui,"Electrical rules (ERC)",ready&&sch){self.start(Task::CheckOnly("erc".into()))}
                    if action(ui,"Board rules (DRC)",ready&&board){self.start(Task::CheckOnly("drc".into()))}
                    if action(ui,"Schematic / board parity",ready&&sch&&board){self.start(Task::CheckOnly("parity".into()))}
                    ui.separator();
                    if action(ui,"Measure    M",board){self.tool(Tool::Measure)}
                    if action(ui,"Clear ruler",native){self.layout.ruler=None;self.layout.anchor=None;}
                    if action(ui,"Net membership",ready&&sch){self.search_items(3);self.start(Task::Nets)}
                    if action(ui,"Footprints",board){self.search_items(2)}
                    if action(ui,"Symbols",sch){self.search_items(1)}
                    if action(ui,"Problems and logs",true){self.bottom=true;}
                });
                ui.menu_button("Tools",|ui|{
                    if action(ui,"Command palette    Ctrl+P",true){self.palette=true}
                    if action(ui,"Run ngspice specification…",ready){self.simulation()}
                    if action(ui,"Copy project revision",p.is_some()){ctx.copy_text(p.as_ref().unwrap().revision.clone())}
                    if action(ui,"Copy MCP server configuration",p.is_some()){
                        let exe=std::env::current_exe().unwrap().with_file_name(format!("pcbworkbench{}",std::env::consts::EXE_SUFFIX));
                        ctx.copy_text(serde_json::to_string_pretty(&json!({"mcpServers":{"pcbworkbench":{"command":exe,"args":["mcp","--stdio","--root",p.as_ref().unwrap().root,"--out",cache_dir().with_file_name("PCB Workbench Reports")]}}})).unwrap());
                        self.status="Copied MCP configuration for this project folder".into();self.bottom=true;
                    }
                    if action(ui,"Cancel running job",!idle){self.cancel.stop();self.next_preview=false}
                });
                ui.menu_button("Preferences",|ui|{
                    if ui.checkbox(&mut self.dark,"Dark theme").changed(){self.theme()}
                    ui.checkbox(&mut self.layout.mil,"Display distances in mil");
                    ui.checkbox(&mut self.layout.snap,"Snap to grid and copper");
                    ui.checkbox(&mut self.layout.dots,"Show grid    G");
                    ui.checkbox(&mut self.layout.contrast,"Dim inactive layers");
                    ui.checkbox(&mut self.layout.crosshair,"Full crosshair");
                    ui.checkbox(&mut self.layout.show_ref,"Reference labels");
                    ui.checkbox(&mut self.layout.show_net,"Track net names");
                    if action(ui,"Reset panels",true){self.left=true;self.right=true;self.bottom=false;self.layout.props=false;self.layout.panel=0}
                });
                ui.menu_button("Help",|ui|{if action(ui,"Workbench guide    F1",true){self.help=true}});
            });
        });
        if self.pending.is_some() {
            Modal::new(Id::new("pending")).show(ctx,|ui|{
                ui.heading("Staged changes");
                ui.label("Opening another design clears the staged changes in memory. Saved copies are retained.");
                if ui.button("Keep working").clicked(){self.pending=None;}
                if ui.button("Discard staged changes and open").clicked()&&let Some(path)=self.pending.take(){self.layout.additions.clear();self.start(Task::Open(path))}
            });
        }
        Window::new("PCB Workbench guide").open(&mut self.help).default_width(490.).show(ctx,|ui|{
            ui.heading("Review a saved design");
            ui.label("Open a sample from File. Drag to pan, scroll to zoom and press F to fit. Click an object for properties or use Ctrl+F to find a reference. Use Appearance to hide layers and highlight a net.");
            ui.label("Layout shows indexed geometry. Zone outlines, pad shapes, text and footprint markers are simplified. Use KiCad plot for exact artwork on one layer. F8 checks saved design files.");
            ui.heading("Work on a copy");
            ui.label("M measures between clicks. Choose a copper layer and net, then X starts a chain and V places a through via. Esc ends a tool. Ctrl+Z and Ctrl+Y undo and redo staged additions. Cyan marks are proposals.");
            ui.label("Save and check candidate writes another project under the chosen output folder and runs KiCad checks. Check results cover that copy. Use KiCad for full layout and schematic editing.");
            ui.heading("Local agents");
            ui.label("Tools can copy an MCP configuration for your local client. The server reads the project directory, writes to its output folder and uses saved revisions. No inference runs in the desktop application.");
        });
    }
    pub fn options(&mut self, ctx: &Context) {
        let Some(p) = self.p.clone() else { return };
        TopBottomPanel::top("options").show(ctx, |ui| {
            compact(ui);
            ui.horizontal_wrapped(|ui| {
                for (tool, title, hint) in TOOLS {
                    if ui
                        .selectable_label(self.layout.tool == tool, title)
                        .on_hover_text(hint)
                        .clicked()
                    {
                        self.tool(tool)
                    }
                }
                ui.separator();
                ComboBox::from_id_salt("active_layer")
                    .width(102.)
                    .selected_text(RichText::new(&self.layer).color(color(&self.layer)))
                    .show_ui(ui, |ui| {
                        for v in &p.rows["layers"] {
                            let l = strval(v, "name");
                            if ui.selectable_value(&mut self.layer, l.into(), l).clicked() {
                                self.layout.hidden.remove(l);
                            }
                        }
                    });
                let s = &mut self.layout;
                ComboBox::from_id_salt("grid")
                    .width(108.)
                    .selected_text(format!("Grid  {} mm", s.grid))
                    .show_ui(ui, |ui| {
                        for g in [0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1., 1.27, 2.54, 5.] {
                            ui.selectable_value(&mut s.grid, g, format!("{g} mm"));
                        }
                    });
                ui.toggle_value(&mut s.snap, "Snap");
                ui.toggle_value(&mut s.dots, "Grid");
                ui.toggle_value(&mut s.contrast, "Dim");
                if ui
                    .button(if s.mil { "mil" } else { "mm" })
                    .on_hover_text("Change ruler and status units")
                    .clicked()
                {
                    s.mil = !s.mil
                }
                if matches!(s.tool, Tool::Track | Tool::Line | Tool::Box) {
                    ui.add(
                        DragValue::new(&mut s.width)
                            .speed(0.01)
                            .range(0.01..=10.)
                            .prefix("Width  ")
                            .suffix(" mm"),
                    );
                }
                if s.tool == Tool::Via {
                    ui.add(
                        DragValue::new(&mut s.dia)
                            .speed(0.01)
                            .range(0.05..=10.)
                            .prefix("Via  ")
                            .suffix(" mm"),
                    );
                    ui.add(
                        DragValue::new(&mut s.drill)
                            .speed(0.01)
                            .range(0.01..=10.)
                            .prefix("Drill  ")
                            .suffix(" mm"),
                    );
                }
                if s.tool == Tool::Text {
                    ui.add(TextEdit::singleline(&mut s.text).desired_width(110.));
                }
                if matches!(s.tool, Tool::Via | Tool::Track)
                    && ui
                        .button(if s.net.is_empty() {
                            "Choose net"
                        } else {
                            &s.net
                        })
                        .clicked()
                {
                    s.panel = 2;
                    self.chat.open = false;
                    self.right = true
                }
                if ui
                    .add_enabled(!s.additions.is_empty(), Button::new("Undo"))
                    .clicked()
                {
                    s.undo(false)
                }
                if ui
                    .add_enabled(!s.redo.is_empty(), Button::new("Redo"))
                    .clicked()
                {
                    s.undo(true)
                }
                if !s.additions.is_empty()
                    && ui
                        .add_enabled(
                            !self.stale && self.busy.is_none(),
                            Button::new(format!("Check copy ({})", s.additions.len())),
                        )
                        .clicked()
                {
                    self.review_copy()
                }
            });
        });
    }
    pub fn readout(&mut self, ctx: &Context) {
        let s = &self.layout;
        let Some(p) = &self.p else { return };
        TopBottomPanel::bottom("coordinates").show(ctx, |ui| {
            compact(ui);
            ui.horizontal_wrapped(|ui| {
                for (title, n) in [
                    ("Pads", p.rows["pads"].len()),
                    ("Vias", s.vias),
                    ("Tracks", s.tracks),
                    (
                        "Nets",
                        p.rows["board_nets"]
                            .iter()
                            .filter(|v| v["name"] != "")
                            .count(),
                    ),
                    ("Copper", p.copper_layers().len()),
                ] {
                    ui.weak(title);
                    ui.strong(n.to_string());
                    ui.separator();
                }
                let delta = |i: usize| s.units((s.cursor[i] - s.origin[i]) as f64 / 1e6);
                ui.monospace(format!("X {}    Y {}", delta(0), delta(1)));
                if let Some((a, b)) = s.ruler {
                    ui.separator();
                    ui.monospace(format!("Ruler {}", s.units(layout::distance(a, b))));
                }
                if let Some(trace) = &s.trace {
                    ui.separator();
                    ui.label(format!(
                        "{}   {} straight",
                        s.net,
                        s.units(trace["length_mm"].as_f64().unwrap_or_default())
                    ));
                }
            });
        });
    }
    pub fn appearance(&mut self, ctx: &Context, p: &Project) {
        SidePanel::right("appearance").default_width(235.).width_range(208.0..=450.).show(ctx,|ui|{
            compact(ui);
            let s=&mut self.layout;
            ui.add_space(5.);
            ui.strong("Appearance");
            ui.horizontal(|ui|{for (i,n) in ["Layers","Objects","Nets"].iter().enumerate(){ui.selectable_value(&mut s.panel,i,*n);}});
            ui.separator();
            if s.panel==2{
                ui.add(TextEdit::singleline(&mut s.filter).hint_text("Filter board nets"));
                if let Some(v)=&s.trace{
                    ui.strong(&s.net);
                    ui.label(format!("{} pads   {} vias   {} tracks",v["pads"],v["vias"],v["segments"]));
                    ui.label(format!("Straight tracks   {}",s.units(v["length_mm"].as_f64().unwrap_or_default())));
                    ui.horizontal(|ui|{
                        if ui.button("Fit net").clicked(){s.fit_net=true;s.fit=true}
                        if ui.button("Clear highlight").clicked(){s.set_net(p,"")}
                    });
                }
            }else if s.panel==0{
                ui.horizontal(|ui|{
                    if ui.button("All").clicked(){s.hidden.clear()}
                    if ui.button("Isolate").clicked(){s.hidden=p.rows["layers"].iter().map(|v|strval(v,"name")).filter(|l|*l!=self.layer&&*l!="Edge.Cuts").map(str::to_owned).collect();}
                    if ui.button("Copper").clicked(){s.hidden=p.rows["layers"].iter().map(|v|strval(v,"name")).filter(|l|!l.ends_with(".Cu")&&*l!="Edge.Cuts").map(str::to_owned).collect();}
                });
            }
            ScrollArea::vertical().id_salt(("visibility",s.panel)).max_height((ui.available_height()-175.).max(95.)).auto_shrink([false,false]).show(ui,|ui|{
                match s.panel{
                    0=>for v in &p.rows["layers"]{
                        let l=strval(v,"name");
                        ui.horizontal(|ui|{
                            let mut on=!s.hidden.contains(l);
                            if ui.checkbox(&mut on,"").changed(){if on{s.hidden.remove(l);}else{s.hidden.insert(l.into());}}
                            let (r,_)=ui.allocate_exact_size(Vec2::splat(11.),Sense::hover());
                            ui.painter().rect_filled(r,2.,color(l));
                            if ui.selectable_label(self.layer==l,l).clicked(){self.layer=l.into();s.hidden.remove(l);}
                        });
                    }
                    1=>{for (flag,name) in s.visible.iter_mut().zip(OBJECTS){ui.checkbox(flag,name);}
                        ui.separator();ui.weak("Outlines include zones and rule areas. The KiCad plot shows rendered artwork.");}
                    _=>{let q=s.filter.to_lowercase();for v in &p.rows["board_nets"]{
                        let n=strval(v,"name");
                        if !n.is_empty()&&n.to_lowercase().contains(&q)&&ui.add(Button::selectable(n==s.net,n).truncate()).on_hover_text(n).clicked(){s.set_net(p,n)}
                    }}
                }
            });
            ui.separator();
            ui.add(Slider::new(&mut s.opacity,0.1..=1.).text("Opacity").show_value(false));
            ui.horizontal(|ui|{ui.strong("Selection filter");if ui.small_button("All").clicked(){s.selectable.fill(true)}
if ui.small_button("None").clicked(){s.selectable.fill(false)}});
            Grid::new("filters").num_columns(2).show(ui,|ui|{
                for (i,(flag,title)) in s.selectable.iter_mut().zip(OBJECTS).enumerate(){ui.checkbox(flag,title);if i%2==1{ui.end_row();}}
            });
        });
    }
}

impl App {
    pub fn view_rail(&mut self, ctx: &Context) {
        SidePanel::left("view_rail")
            .resizable(false)
            .exact_width(32.)
            .frame(
                Frame::new()
                    .inner_margin(Margin::symmetric(3, 6))
                    .fill(ctx.style().visuals.panel_fill),
            )
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 4.;
                let s = &mut self.layout;
                for (i, (hint, active)) in [
                    ("Fit board   F", false),
                    ("Zoom in", false),
                    ("Zoom out", false),
                    ("Show grid   G", s.dots),
                    ("Full crosshair", s.crosshair),
                    ("Reference labels", s.show_ref),
                    ("Show net names on long segments", s.show_net),
                    ("Dim inactive layers", s.contrast),
                    ("Ruler   M", s.tool == Tool::Measure),
                    ("Clear measurement", false),
                ]
                .into_iter()
                .enumerate()
                {
                    if i == 3 || i == 8 {
                        ui.separator();
                    }
                    let response = ui
                        .add_sized([26., 26.], Button::selectable(active, ""))
                        .on_hover_text(hint);
                    let c = response.rect.center();
                    let pen = ui.painter();
                    let ink = if active {
                        Color32::from_rgb(151, 224, 255)
                    } else {
                        ui.visuals().text_color()
                    };
                    let stroke = Stroke::new(1.45_f32, ink);
                    let line = |x, y, u, v| {
                        pen.line_segment([c + vec2(x, y), c + vec2(u, v)], stroke);
                    };
                    match i {
                        0 => {
                            for dx in [-1., 1.] {
                                for dy in [-1., 1.] {
                                    line(dx * 7., dy * 7., dx * 3., dy * 7.);
                                    line(dx * 7., dy * 7., dx * 7., dy * 3.);
                                }
                            }
                        }
                        1 | 2 => {
                            pen.circle_stroke(c - vec2(2., 2.), 5.2, stroke);
                            line(2., 2., 7., 7.);
                            line(-5., -2., 1., -2.);
                            if i == 1 {
                                line(-2., -5., -2., 1.);
                            }
                        }
                        3 => {
                            for x in [-6., 0., 6.] {
                                for y in [-6., 0., 6.] {
                                    pen.circle_filled(c + vec2(x, y), 1.35, ink);
                                }
                            }
                        }
                        4 => {
                            line(-8., 0., 8., 0.);
                            line(0., -8., 0., 8.);
                            pen.circle_stroke(c, 4., stroke);
                        }
                        5 => {
                            pen.text(c, Align2::CENTER_CENTER, "R1", FontId::monospace(13.), ink);
                        }
                        6 => {
                            line(-6., 4., -2., 4.);
                            line(-2., 4., 3., -4.);
                            line(3., -4., 6., -4.);
                            for t in [-1., 1.] {
                                pen.circle_filled(c + vec2(6. * t, -4. * t), 2.5, ink);
                            }
                        }
                        7 => {
                            for y in [-4., 0., 4.] {
                                line(-7., y - 2., 0., y + 2.);
                                line(0., y + 2., 7., y - 2.);
                            }
                        }
                        8 => {
                            line(-7., 5., 5., -7.);
                            line(-5., 7., 7., -5.);
                            for d in [-6., -2., 2., 6.] {
                                line(d - 1., -d - 1., d + 1., -d + 1.);
                            }
                        }
                        _ => {
                            line(-5., -5., 5., 5.);
                            line(-5., 5., 5., -5.);
                        }
                    }
                    if response.clicked() {
                        match i {
                            0 => s.fit = true,
                            1 => s.zoom = (s.zoom * 1.35).min(1500.),
                            2 => s.zoom = (s.zoom / 1.35).max(0.01),
                            3 => s.dots = !s.dots,
                            4 => s.crosshair = !s.crosshair,
                            5 => s.show_ref = !s.show_ref,
                            6 => s.show_net = !s.show_net,
                            7 => s.contrast = !s.contrast,
                            8 => s.change_tool(if active { Tool::Select } else { Tool::Measure }),
                            _ => {
                                s.ruler = None;
                                s.anchor = None;
                            }
                        }
                    }
                }
            });
    }
}
