use super::*;
const BLUE: Color32 = Color32::from_rgb(34, 94, 199);
fn brand(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(28., 28.), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 7., BLUE);
    for i in 0..2 {
        let a = r.left_top() + vec2(6., 10. + 9. * i as f32);
        let b = a + vec2(16., -4.);
        p.line(
            vec![a, a + vec2(6., 0.), a + vec2(10., -4.), b],
            Stroke::new(1.6_f32, Color32::WHITE),
        );
        for at in [a, b] {
            p.circle_filled(at, 2.3, Color32::WHITE);
        }
    }
}
fn head(ui: &mut Ui, text: &str) {
    ui.add_space(6.);
    ui.label(RichText::new(text).size(12.).strong().weak());
    ui.add_space(3.);
}
fn frame(ctx: &Context) -> Frame {
    Frame::new()
        .inner_margin(Margin::symmetric(10, 7))
        .fill(ctx.style().visuals.panel_fill)
}
fn primary(text: &str) -> Button<'_> {
    Button::new(RichText::new(text).color(Color32::WHITE).strong()).fill(BLUE)
}
fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(17.).strong());
}
fn label(ui: &mut Ui, k: &str, v: impl ToString) {
    ui.label(RichText::new(k).weak().size(13.));
    ui.add(Label::new(v.to_string()).wrap().selectable(true));
    ui.add_space(4.);
}
impl App {
    pub fn pick(&mut self) {
        if self.busy.is_none()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("KiCad", &["kicad_pro", "kicad_sch", "kicad_pcb"])
                .pick_file()
        {
            self.start(Task::Open(path))
        }
    }
    pub fn actions(&mut self, ui: &mut Ui) {
        for (kind, title) in [
            ("schematic", "Schematic SVG"),
            ("board", "Board SVG"),
            ("bom", "Bill of materials"),
            ("netlist", "Netlist"),
            ("gerbers", "Gerber files"),
            ("drill", "Drill files"),
            ("manufacturing", "Checked manufacturing package"),
        ] {
            let ok = self.p.as_ref().is_some_and(|p| match kind {
                "schematic" | "bom" | "netlist" => p.sch.is_some(),
                "manufacturing" => p.sch.is_some() && p.pcb.is_some(),
                _ => p.pcb.is_some(),
            });
            if ui.add_enabled(ok, Button::new(title)).clicked() {
                ui.close();
                if let Some(out) = rfd::FileDialog::new()
                    .set_title("Choose output folder")
                    .pick_folder()
                {
                    self.start(Task::Export(kind.into(), out))
                }
            }
        }
    }
    fn toolbar(&mut self, ctx: &Context) {
        let ready = self.p.is_some() && self.busy.is_none() && !self.stale;
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, k));
        if key(Key::O) {
            self.pick()
        }
        if key(Key::P) {
            self.palette = !self.palette
        }
        if key(Key::F) {
            self.layout.props = false;
            self.left = true;
            self.focus_search = true;
            self.section = if self.board { 2 } else { 1 }
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.palette = false;
            self.help = false;
            if self.is_layout() {
                self.layout.change_tool(layout::Tool::Select)
            }
        }
        if self.busy.is_none()
            && let Some(path) =
                ctx.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()))
        {
            self.start(Task::Open(path))
        }
        self.menus(ctx, ready);
        TopBottomPanel::top("toolbar")
            .frame(frame(ctx))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    brand(ui);
                    heading(ui, "PCB Workbench");
                    ui.separator();
                    if ui
                        .add_enabled(self.busy.is_none(), Button::new("Open"))
                        .on_hover_text("Open project  Ctrl+O")
                        .clicked()
                    {
                        self.pick()
                    }
                    if ui
                        .add_enabled(ready, primary("Run checks"))
                        .on_hover_text("Check saved files with KiCad")
                        .clicked()
                    {
                        self.start(Task::Checks)
                    }
                    ui.add_enabled_ui(ready, |ui| {
                        ui.menu_button("Export", |ui| self.actions(ui));
                    });
                    if let Some(path) = self.candidate.clone()
                        && ui
                            .add_enabled(self.busy.is_none(), Button::new("Open candidate"))
                            .clicked()
                    {
                        self.start(Task::Open(path))
                    }
                    let agent_running = self.chat.busy();
                    ui.toggle_value(
                        &mut self.chat.open,
                        if agent_running { "Agent •" } else { "Agent" },
                    )
                    .on_hover_text("Focus Agent   Ctrl+J");
                    if ui
                        .button("Commands")
                        .on_hover_text("Command palette  Ctrl+P")
                        .clicked()
                    {
                        self.palette = true
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .button(if self.dark { "Light" } else { "Dark" })
                            .on_hover_text("Change theme")
                            .clicked()
                        {
                            self.dark = !self.dark;
                            self.theme()
                        }
                        if self.p.is_some() {
                            if ui
                                .button("Open in KiCad")
                                .on_hover_text("Launch the full editor for the saved document")
                                .clicked()
                            {
                                self.editor()
                            }
                            if ui.available_width() > 130.
                                && let Some(p) = &self.p
                            {
                                ui.add(
                                    Label::new(
                                        RichText::new(
                                            p.source.file_stem().unwrap().to_string_lossy(),
                                        )
                                        .strong(),
                                    )
                                    .truncate(),
                                );
                            }
                        }
                    });
                });
            });
        if self.is_layout() {
            self.options(ctx)
        }
        if self.palette {
            Window::new("Commands")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_TOP, [0., 80.])
                .default_width(360.)
                .show(ctx, |ui| {
                    ui.set_min_width(310.);
                    self.command_list(ui, ready);
                    ui.separator();
                    if ui.button("Close    Esc").clicked() {
                        self.palette = false
                    }
                });
        }
    }
    fn bottom(&mut self, ctx: &Context) {
        TopBottomPanel::bottom("foot")
            .frame(frame(ctx).inner_margin(Margin::symmetric(12, 4)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let layout = self.is_layout();
                    ui.toggle_value(
                        &mut self.left,
                        if layout { "Properties" } else { "Navigator" },
                    );
                    ui.toggle_value(&mut self.bottom, format!("Problems  {}", self.issues.len()));
                    let mut details = self.right && !self.chat.open;
                    if ui
                        .toggle_value(
                            &mut details,
                            if layout { "Appearance" } else { "Inspector" },
                        )
                        .clicked()
                    {
                        self.chat.open = false;
                        self.right = details;
                    }
                    if let Some(p) = self.p.clone() {
                        ui.separator();
                        ui.small(format!("Rev  {}", &p.revision[..10]))
                            .on_hover_text(&p.revision);
                        if self.stale {
                            ui.colored_label(Color32::from_rgb(216, 125, 25), "Stale");
                            if ui
                                .add_enabled(self.busy.is_none(), Button::new("Reload"))
                                .clicked()
                            {
                                self.start(Task::Open(p.source.clone()))
                            }
                        } else {
                            ui.small(&self.assessment);
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(name) = &self.busy {
                            if ui.button("Cancel").clicked() {
                                self.cancel.stop();
                                self.next_preview = false
                            }
                            ui.spinner();
                            ui.label(name);
                        } else {
                            if layout {
                                ui.small(format!(
                                    "{} staged   •   Saved source unchanged",
                                    self.layout.additions.len()
                                ));
                            } else {
                                ui.small("Saved files only");
                            }
                        }
                    });
                });
            });
        if self.is_layout() {
            self.readout(ctx)
        }
        if !self.bottom {
            return;
        }
        TopBottomPanel::bottom("problems")
            .resizable(true)
            .height_range(76.0..=350.0)
            .default_height(132.)
            .frame(frame(ctx))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.strong("Problems");
                    ui.separator();
                    let status = RichText::new(&self.status);
                    ui.add(
                        Label::new(if self.error {
                            status.color(ui.visuals().error_fg_color)
                        } else {
                            status
                        })
                        .truncate(),
                    )
                    .on_hover_text(&self.status);
                    if let Some(o) = &self.output
                        && ui
                            .small_button("Copy output path")
                            .on_hover_text(o.display().to_string())
                            .clicked()
                    {
                        ctx.copy_text(o.display().to_string())
                    }
                });
                ui.separator();
                let mut chosen = None;
                ScrollArea::vertical().id_salt("findings").show(ui, |ui| {
                    self.group_controls(ui);
                    if self.issues.is_empty() {
                        ui.weak(if self.p.is_none() {
                            "Open a project to inspect its saved design."
                        } else if self.assessment == "Not checked" {
                            "Run checks to see electrical and board rule findings."
                        } else {
                            "No findings listed. Refer to the check status above."
                        });
                    }
                    for issue in self.issues.iter().take(1000) {
                        let (title, color) = match strval(issue, "severity") {
                            "warning" => ("!  Warning", Color32::from_rgb(184, 114, 7)),
                            "error" => ("!  Error", ui.visuals().error_fg_color),
                            _ => ("–  Exclusion", ui.visuals().weak_text_color()),
                        };
                        ui.horizontal(|ui| {
                            ui.colored_label(color, title);
                            ui.monospace(strval(issue, "rule"));
                            if ui.small_button("Explain").clicked() {
                                self.chat.open = true;
                                self.chat.text = format!(
                                    "Explain this selected finding {}",
                                    strval(issue, "rule")
                                );
                                self.chat.focus = true;
                                chosen = Some(issue.clone());
                            }
                            if ui.link(strval(issue, "message")).clicked() {
                                chosen = Some(issue.clone())
                            }
                        });
                    }
                    if self.issues.len() > 1000 {
                        ui.label(format!(
                            "Showing 1,000 of {}. Use the report for all issues.",
                            self.issues.len()
                        ));
                    }
                    if !self.logs.is_empty() {
                        ui.collapsing("Raw logs", |ui| {
                            ui.add(
                                Label::new(RichText::new(&self.logs).monospace().size(12.))
                                    .wrap()
                                    .selectable(true),
                            );
                        });
                    }
                });
                if let Some(v) = chosen {
                    self.select(v)
                }
            });
    }
    fn navigator(&mut self, ctx: &Context, p: &Project) {
        SidePanel::left("nav")
            .resizable(true)
            .default_width(240.)
            .width_range(192.0..=410.0)
            .frame(frame(ctx))
            .show(ctx, |ui| {
                if self.is_layout() {
                    self.left_tabs(ui);
                }
                head(ui, "NAVIGATOR");
                let names = ["Project", "Components", "Footprints", "Nets", "Layers"];
                ComboBox::from_id_salt("sections")
                    .width(ui.available_width())
                    .selected_text(names[self.section])
                    .show_ui(ui, |ui| {
                        for (i, k) in names.iter().enumerate() {
                            if ui.selectable_value(&mut self.section, i, *k).clicked() {
                                self.search.clear();
                                if i == 3 && self.nets.is_empty() && self.busy.is_none() {
                                    self.start(Task::Nets)
                                }
                            }
                        }
                    });
                let resp = ui.add(
                    TextEdit::singleline(&mut self.search)
                        .desired_width(f32::INFINITY)
                        .hint_text("Search    Ctrl+F"),
                );
                if self.focus_search {
                    resp.request_focus();
                    self.focus_search = false
                }
                let q = self.search.to_lowercase();
                ui.separator();
                ScrollArea::vertical()
                    .id_salt(("navlist", self.section))
                    .show(ui, |ui| {
                        if self.section == 0 {
                            head(ui, "FILES");
                            for f in p.files.keys() {
                                if !f.to_string_lossy().to_lowercase().contains(&q) {
                                    continue;
                                }
                                let active = if self.board {
                                    p.pcb.as_ref() == Some(f)
                                } else {
                                    p.rows["sheets"].get(self.sheet).is_some_and(|x| {
                                        x["document"] == f.to_string_lossy().as_ref()
                                    })
                                };
                                if ui
                                    .add(Button::selectable(active, f.to_string_lossy()).truncate())
                                    .on_hover_text(f.display().to_string())
                                    .clicked()
                                {
                                    if p.pcb.as_ref() == Some(f) {
                                        self.open_layout()
                                    } else if let Some(i) = p.rows["sheets"]
                                        .iter()
                                        .position(|s| strval(s, "document") == f.to_string_lossy())
                                    {
                                        self.preview(false, i)
                                    } else {
                                        self.select(json!({"name":f,"blake3":p.files[f]}))
                                    }
                                }
                            }
                            if !p.rows["sheets"].is_empty() {
                                head(ui, "SHEETS");
                                for (i, s) in p.rows["sheets"].iter().enumerate() {
                                    let text = format!(
                                        "{}    {}",
                                        strval(s, "page"),
                                        strval(s, "document")
                                    );
                                    if text.to_lowercase().contains(&q)
                                        && ui
                                            .add(
                                                Button::selectable(
                                                    !self.board && self.sheet == i,
                                                    text,
                                                )
                                                .truncate(),
                                            )
                                            .clicked()
                                    {
                                        self.preview(false, i)
                                    }
                                }
                            }
                            head(ui, "DESIGN");
                            for (i, k) in [(1, "components"), (2, "footprints"), (4, "layers")] {
                                if ui
                                    .link(format!("{}   {}", names[i], p.rows[k].len()))
                                    .clicked()
                                {
                                    self.section = i;
                                    self.search.clear()
                                }
                            }
                        } else {
                            let list = match self.section {
                                1 => &p.rows["components"],
                                2 => &p.rows["footprints"],
                                3 => &self.nets,
                                _ => &p.rows["layers"],
                            };
                            let filtered: Vec<_> = list
                                .iter()
                                .filter(|v| {
                                    q.is_empty()
                                        || ["reference", "name", "value", "footprint"]
                                            .iter()
                                            .any(|k| strval(v, k).to_lowercase().contains(&q))
                                })
                                .collect();
                            let mut chosen = None;
                            if self.section == 3 && self.nets.is_empty() && self.busy.is_none() {
                                if ui.button("Load logical nets").clicked() {
                                    self.start(Task::Nets)
                                }
                                return;
                            }
                            ui.small(format!("{} results", filtered.len()));
                            for v in filtered.iter().take(600) {
                                let text = if self.section <= 2 {
                                    format!("{}   {}", strval(v, "reference"), strval(v, "value"))
                                } else {
                                    strval(v, "name").to_owned()
                                };
                                let selected =
                                    self.sel.as_ref().is_some_and(|s| s["id"] == v["id"]);
                                if ui
                                    .add(Button::selectable(selected, text).truncate())
                                    .clicked()
                                {
                                    chosen = Some((*v).clone())
                                }
                            }
                            if filtered.len() > 600 {
                                ui.weak("Showing first 600. Refine the search.");
                            }
                            if let Some(v) = chosen {
                                if self.section == 4 {
                                    self.layer = strval(&v, "name").into();
                                    self.open_layout()
                                }
                                self.select(v);
                            }
                        }
                    });
            });
    }
    fn inspector(&mut self, ctx: &Context, p: &Project) {
        let native = self.is_layout();
        (if native {
            SidePanel::left("board_properties")
        } else {
            SidePanel::right("details")
        })
        .resizable(true)
        .width_range(205.0..=480.0)
        .default_width(263.)
        .frame(frame(ctx))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if native {
                    self.left_tabs(ui)
                } else {
                    head(ui, "INSPECTOR");
                }
                if self.sel.is_some() && ui.small_button("Clear").clicked() {
                    self.sel = None;
                    self.canvas.mark = None
                }
            });
            ui.separator();
            ScrollArea::vertical().show(ui, |ui| {
                if let Some(v) = self.sel.clone() {
                    let title = ["reference", "rule", "name"]
                        .iter()
                        .map(|s| strval(&v, s))
                        .find(|s| !s.is_empty())
                        .unwrap_or("Item");
                    heading(ui, title);
                    for key in [
                        "value",
                        "footprint",
                        "lib_id",
                        "pin",
                        "layer",
                        "type",
                        "board_net",
                        "severity",
                        "message",
                        "document",
                        "uuid",
                        "sheet",
                        "blake3",
                    ] {
                        if let Some(t) = v[key].as_str().filter(|s| !s.is_empty()) {
                            label(ui, &key.replace('_', " "), t);
                        }
                    }
                    if let Some(pos) = position(&v) {
                        label(ui, "Location", format!("{:.4}, {:.4} mm", pos.x, pos.y))
                    }
                    for k in ["width_nm", "drill_nm"] {
                        if let Some(n) = v[k].as_f64() {
                            label(ui, k.trim_end_matches("_nm"), self.layout.units(n / 1e6));
                        }
                    }
                    if let Some(net) = v["board_net"].as_str().filter(|n| !n.is_empty())
                        && ui.button("Highlight this net").clicked()
                    {
                        self.open_layout();
                        self.layout.set_net(p, net);
                        self.right = true;
                        self.layout.panel = 2;
                    }
                    if ui.button("Copy item JSON").clicked() {
                        ctx.copy_text(v.to_string())
                    }
                    let reference = strval(&v, "reference");
                    if v["type"] == "expected_pad" {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            "Library projection · no board pad",
                        );
                        label(ui, "Source", strval(&v, "library"));
                    }
                    let number = strval(&v, "pin");
                    if !reference.is_empty() && !number.is_empty() {
                        if let [pin] = p.terminal_rows(reference, number, "pins")[..]
                            && let Some(fp) = p.footprint_for_pin(pin)
                        {
                            if self.board
                                && v["parent"] == fp["id"]
                                && ui.button("Show schematic pin").clicked()
                            {
                                self.select(pin.clone());
                            } else if !self.board && v["id"] == pin["id"] {
                                for kind in ["pads", "expected_pads"] {
                                    for pad in p.terminal_rows(reference, number, kind) {
                                        if pad["parent"] == fp["id"]
                                            && ui
                                                .button(if kind == "pads" {
                                                    "Show board pad"
                                                } else {
                                                    "Show expected location"
                                                })
                                                .clicked()
                                        {
                                            self.open_layout();
                                            self.select(pad.clone());
                                        }
                                    }
                                }
                            }
                        } else {
                            ui.weak("No unique pin and footprint mapping.");
                        }
                    } else if !reference.is_empty() {
                        let other = if self.board {
                            "components"
                        } else {
                            "footprints"
                        };
                        let mut matches =
                            p.rows[other].iter().filter(|r| r["reference"] == reference);
                        if let Some(row) = matches.next()
                            && matches.next().is_none()
                            && ui
                                .button(if self.board {
                                    "Show in schematic"
                                } else {
                                    "Show on board"
                                })
                                .clicked()
                        {
                            self.select(row.clone());
                        }
                    }
                    if let Some(nodes) = v["members"].as_array() {
                        head(ui, "LOGICAL MEMBERS");
                        for node in nodes {
                            let name = strval(node, "reference");
                            let pin = strval(node, "pin");
                            if ui.link(format!("{name}  ·  Pin {pin}")).clicked()
                                && let [row] = p.terminal_rows(name, pin, "pins")[..]
                            {
                                self.select(row.clone())
                            }
                        }
                    }
                    ui.collapsing("All fields", |ui| {
                        ui.add(
                            Label::new(
                                RichText::new(serde_json::to_string_pretty(&v).unwrap())
                                    .monospace()
                                    .size(12.),
                            )
                            .wrap()
                            .selectable(true),
                        );
                    });
                } else {
                    heading(ui, &p.source.file_stem().unwrap().to_string_lossy());
                    label(ui, "Location", p.root.display());
                    ui.separator();
                    for (key, name) in [
                        ("sheets", "Sheets"),
                        ("components", "Schematic symbols"),
                        ("footprints", "Footprints"),
                        ("pads", "Pads"),
                        ("layers", "Board layers"),
                    ] {
                        ui.horizontal(|ui| {
                            ui.label(name);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.strong(p.rows[key].len().to_string());
                            });
                        });
                    }
                    ui.separator();
                    ui.weak("Select a symbol, footprint, net or finding to inspect it here.");
                }
                if !p.missing.is_empty() || !p.warnings.is_empty() {
                    head(ui, "PARTIAL SUPPORT");
                    for name in &p.missing {
                        ui.colored_label(ui.visuals().error_fg_color, format!("Missing  {name}"));
                    }
                    for w in &p.warnings {
                        ui.label(w);
                    }
                }
            });
        });
    }
    pub fn panels(&mut self, ctx: &Context) {
        self.toolbar(ctx);
        self.bottom(ctx);
        self.chat_panel(ctx);
        if let Some(p) = self.p.clone() {
            if self.left {
                if self.is_layout() && self.layout.props {
                    self.inspector(ctx, &p)
                } else {
                    self.navigator(ctx, &p)
                }
            }
            if self.right && !self.chat.open {
                if self.is_layout() {
                    self.appearance(ctx, &p)
                } else {
                    self.inspector(ctx, &p)
                }
            }
            if self.is_layout() {
                self.view_rail(ctx);
            }
            CentralPanel::default().frame(frame(ctx)).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            p.sch.is_some(),
                            Button::selectable(!self.board, "Schematic"),
                        )
                        .clicked()
                    {
                        self.preview(false, self.sheet)
                    }
                    if ui
                        .add_enabled(
                            p.pcb.is_some(),
                            Button::selectable(self.is_layout(), "Layout"),
                        )
                        .clicked()
                    {
                        self.open_layout()
                    }
                    if ui
                        .add_enabled(
                            p.pcb.is_some(),
                            Button::selectable(self.board && !self.layout.native, "KiCad plot"),
                        )
                        .on_hover_text("KiCad SVG of selected layer and board edge")
                        .clicked()
                    {
                        self.preview(true, self.sheet)
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Fit").on_hover_text("Fit drawing  F").clicked() {
                            self.fit_view()
                        }
                        if ui.button("+").on_hover_text("Zoom in").clicked() {
                            self.zoom_view(1.3)
                        }
                        if ui.button("−").on_hover_text("Zoom out").clicked() {
                            self.zoom_view(1. / 1.3)
                        }
                        if self.is_layout() {
                            ui.weak(format!("{:.1} px/mm", self.layout.zoom));
                        } else if self.board {
                            if ui
                                .link(&self.layer)
                                .on_hover_text("Choose a layer")
                                .clicked()
                            {
                                self.left = true;
                                self.section = 4;
                                self.search.clear()
                            }
                        } else if let Some(s) = p.rows["sheets"].get(self.sheet) {
                            ui.small(format!("Page {}", strval(s, "page")));
                        }
                    });
                });
                ui.separator();
                self.overlay_controls(ui);
                if self.is_layout() {
                    self.layout_canvas(ui, &p)
                } else if self.canvas.drawing.is_some() {
                    if let Some(at) = self.canvas.show(ui) {
                        let kinds = if self.board {
                            ["footprints", "pads"]
                        } else {
                            ["components", "pins"]
                        };
                        let rows = kinds.iter().flat_map(|k| p.rows[*k].iter()).filter(|v| {
                            self.board || v["sheet"] == p.rows["sheets"][self.sheet]["sheet"]
                        });
                        if let Some((_, v)) = rows
                            .filter_map(|r| position(r).map(|x| (x.distance(at), r)))
                            .filter(|(d, _)| *d < 4.)
                            .min_by(|a, b| a.0.total_cmp(&b.0))
                        {
                            self.select(v.clone())
                        }
                    }
                } else {
                    ui.add_space(ui.available_height() * 0.35);
                    ui.vertical_centered(|ui| {
                        if let Some(name) = &self.busy {
                            ui.spinner();
                            ui.label(name);
                        } else {
                            ui.label("Preview unavailable");
                            ui.label(&self.status);
                            if ui.button("Retry preview").clicked() {
                                self.start(Task::Preview)
                            }
                        }
                    });
                }
            });
        } else {
            CentralPanel::default().show(ctx, |ui| {
                ui.add_space(ui.available_height() * 0.18);
                ui.vertical_centered(|ui| {
                    if self.busy.is_some() {
                        ui.spinner();
                        ui.label("Reading project…");
                        return;
                    }
                    ui.label(RichText::new("Open a KiCad design").size(26.).strong());
                    ui.label("Drop a project, schematic or board here to inspect it.");
                    ui.add_space(10.);
                    if ui
                        .add_sized([168., 38.], primary("Open file    Ctrl+O"))
                        .clicked()
                    {
                        self.pick()
                    }
                    if ui.link("Choose a project folder").clicked()
                        && let Some(path) = rfd::FileDialog::new().pick_folder()
                    {
                        self.start(Task::Open(path))
                    }
                    if !self.samples.is_empty() {
                        ui.add_space(14.);
                        head(ui, "SAMPLE PROJECTS");
                        for f in self.samples.clone() {
                            if ui.button(menus::sample_name(&f)).clicked() {
                                self.start(Task::Open(f))
                            }
                        }
                    }
                    if self.error {
                        ui.colored_label(ui.visuals().error_fg_color, &self.status);
                    }
                });
            });
        }
    }
}
