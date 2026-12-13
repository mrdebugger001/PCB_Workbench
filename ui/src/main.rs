#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use canvas::{Canvas, Drawing, position};
use eframe::egui::*;
use notify::{RecursiveMode, Watcher};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use workbench_core::*;
mod bench;
mod canvas;
mod layout;
mod menus;
mod panels;
mod verify;

enum Task {
    Open(PathBuf),
    Preview,
    Review(Proposal, PathBuf),
    Checks,
    CheckOnly(String),
    Export(String, PathBuf),
    Nets,
    Simulation(PathBuf, PathBuf),
}
enum Event {
    Loaded(Arc<Project>),
    Drawing(Arc<Drawing>),
    Evidence(Box<Reply>, Vec<Value>, String),
    Nets(Vec<Value>),
    Changed,
}
struct App {
    runtime: tokio::runtime::Runtime,
    sender: mpsc::Sender<anyhow::Result<Event>>,
    receiver: mpsc::Receiver<anyhow::Result<Event>>,
    ctx: Context,
    watch: Option<notify::RecommendedWatcher>,
    change: Option<Instant>,
    cancel: Cancel,
    p: Option<Arc<Project>>,
    canvas: Canvas,
    layout: layout::LayoutView,
    samples: Vec<PathBuf>,
    candidate: Option<PathBuf>,
    verify: Option<verify::Verify>,
    help: bool,
    command: String,
    pending: Option<PathBuf>,
    board: bool,
    sheet: usize,
    layer: String,
    busy: Option<String>,
    next_preview: bool,
    stale: bool,
    error: bool,
    status: String,
    logs: String,
    section: usize,
    search: String,
    focus_search: bool,
    sel: Option<Value>,
    nets: Vec<Value>,
    issues: Vec<Value>,
    left: bool,
    right: bool,
    bottom: bool,
    palette: bool,
    assessment: String,
    dark: bool,
    output: Option<PathBuf>,
    bench: Option<bench::Bench>,
}
fn strval<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
impl App {
    fn new(cc: &eframe::CreationContext<'_>, path: Option<PathBuf>, start: Instant) -> Self {
        let ctx = cc.egui_ctx.clone();
        let (sender, receiver) = mpsc::channel();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let pref = |k: &str, d: bool| {
            cc.storage
                .and_then(|s| s.get_string(k))
                .map_or(d, |s| s == "true")
        };
        let mut a = Self {
            runtime: rt,
            sender,
            receiver,
            ctx: ctx.clone(),
            watch: None,
            change: None,
            cancel: Cancel::default(),
            p: None,
            canvas: Canvas::new(ctx),
            layout: Default::default(),
            samples: menus::samples(),
            candidate: None,
            verify: verify::Verify::new(),
            help: false,
            command: String::new(),
            pending: None,
            board: false,
            sheet: 0,
            layer: "F.Cu".into(),
            busy: None,
            next_preview: false,
            stale: false,
            error: false,
            status: "Ready".into(),
            logs: String::new(),
            section: 0,
            search: String::new(),
            focus_search: false,
            sel: None,
            nets: vec![],
            issues: vec![],
            left: pref("left", true),
            right: pref("right", true),
            bottom: pref("bottom", false),
            palette: false,
            assessment: "Not checked".into(),
            dark: pref("dark", true),
            output: None,
            bench: bench::Bench::new(start, path.is_some()),
        };
        a.theme();
        if let Some(path) = path {
            a.start(Task::Open(path))
        }
        a
    }
    fn theme(&self) {
        self.ctx
            .set_theme(if self.dark { Theme::Dark } else { Theme::Light });
        self.ctx.all_styles_mut(|s| {
            s.spacing.item_spacing = vec2(7., 5.);
            s.spacing.button_padding = vec2(8., 4.);
            s.spacing.interact_size.y = 24.;
            s.text_styles
                .insert(TextStyle::Body, FontId::proportional(14.));
            s.text_styles
                .insert(TextStyle::Button, FontId::proportional(14.));
            s.text_styles
                .insert(TextStyle::Small, FontId::proportional(12.5));
            if s.visuals.dark_mode {
                s.visuals.panel_fill = Color32::from_rgb(26, 32, 41);
                s.visuals.widgets.noninteractive.fg_stroke.color = Color32::from_rgb(198, 209, 222);
                s.visuals.weak_text_alpha = 0.78;
                s.visuals.widgets.inactive.fg_stroke.color = Color32::from_rgb(218, 226, 236);
                s.visuals.window_fill = Color32::from_rgb(32, 39, 51);
                s.visuals.widgets.inactive.bg_fill = Color32::from_rgb(42, 51, 65);
                s.visuals.widgets.inactive.weak_bg_fill = s.visuals.widgets.inactive.bg_fill;
                s.visuals.selection.bg_fill = Color32::from_rgb(30, 87, 153);
                s.visuals.selection.stroke.color = Color32::from_rgb(201, 234, 255);
                s.visuals.hyperlink_color = Color32::from_rgb(117, 198, 252);
            } else {
                s.visuals.panel_fill = Color32::from_rgb(248, 250, 252);
                s.visuals.window_fill = Color32::WHITE;
                s.visuals.hyperlink_color = Color32::from_rgb(23, 79, 164);
                s.visuals.weak_text_alpha = 0.78;
                s.visuals.widgets.inactive.bg_fill = Color32::from_rgb(235, 239, 245);
                s.visuals.widgets.noninteractive.fg_stroke.color = Color32::from_rgb(48, 62, 82);
                s.visuals.widgets.inactive.fg_stroke.color = Color32::from_rgb(26, 42, 65);
                s.visuals.selection.bg_fill = Color32::from_rgb(206, 229, 255);
                s.visuals.selection.stroke.color = Color32::from_rgb(11, 74, 170);
            }
        });
    }
    fn start(&mut self, task: Task) {
        if self.busy.is_some() {
            if matches!(task, Task::Preview) {
                self.next_preview = true
            }
            return;
        }
        if let Task::Open(ref path) = task
            && !self.layout.additions.is_empty()
        {
            self.pending = Some(path.clone());
            return;
        }
        let p = self.p.clone();
        let mut job = Job::new(cache_dir().with_file_name("PCB Workbench Reports"));
        self.cancel = job.cancel.clone();
        self.busy = Some(
            match task {
                Task::Open(_) => "Opening saved project",
                Task::Preview => "Generating preview",
                Task::Checks | Task::CheckOnly(_) => "Running checks",
                Task::Review(..) => "Checking candidate copy",
                Task::Export(..) => "Exporting files",
                Task::Nets => "Reading KiCad netlist",
                Task::Simulation(..) => "Simulating",
            }
            .into(),
        );
        self.error = false;
        let tx = self.sender.clone();
        let ctx = self.ctx.clone();
        let board = self.board;
        let layer = self.layer.clone();
        let sheet = self.sheet;
        self.runtime.spawn(async move {
            let result = async {
                if let Task::Open(path) = task {
                    let project =
                        tokio::task::spawn_blocking(move || Project::open(path)).await??;
                    job.cancel.check()?;
                    return Ok(Event::Loaded(Arc::new(project)));
                }
                let Some(p) = p else {
                    anyhow::bail!("Open a KiCad project first")
                };
                let page = p.rows["sheets"].get(sheet);
                let x = |kind: &str| Export {
                    kind: kind.into(),
                    page: page.map(|v| strval(v, "page").into()),
                    layers: Some(
                        if layer == "Edge.Cuts"
                            || !p.rows["layers"].iter().any(|v| v["name"] == "Edge.Cuts")
                        {
                            vec![layer.clone()]
                        } else {
                            vec![layer.clone(), "Edge.Cuts".into()]
                        },
                    ),
                };
                let reply = match task {
                    Task::Open(_) => unreachable!(),
                    Task::Review(plan, out) => {
                        job.out = out;
                        review(&p, &plan, &job, &Engine::detect().await?).await?
                    }
                    Task::Simulation(spec, out) => {
                        job.out = out;
                        simulate(&p, &Simulation::read(&spec)?, &job).await?
                    }
                    Task::Nets => {
                        return Ok(Event::Nets(nets(&p, &Engine::detect().await?, &job).await?));
                    }
                    Task::Preview => {
                        let e = Engine::detect().await?;
                        let bytes =
                            derived(&p, &e, &job, &x(if board { "board" } else { "schematic" }))
                                .await?;
                        job.cancel.check()?;
                        let drawing = Drawing::load(
                            &bytes,
                            &p,
                            board,
                            page.map_or("", |v| strval(v, "sheet")),
                            &e.version,
                        )?;
                        return Ok(Event::Drawing(Arc::new(drawing)));
                    }
                    Task::CheckOnly(check) => {
                        operate(
                            &p,
                            &job,
                            &Engine::detect().await?,
                            &[check],
                            None,
                            Value::Null,
                        )
                        .await?
                    }
                    Task::Checks => {
                        let checks = match (p.sch.is_some(), p.pcb.is_some()) {
                            (true, true) => vec!["erc", "drc", "parity"],
                            (false, _) => vec!["drc"],
                            _ => vec!["erc"],
                        };
                        operate(
                            &p,
                            &job,
                            &Engine::detect().await?,
                            &checks.into_iter().map(String::from).collect::<Vec<_>>(),
                            None,
                            Value::Null,
                        )
                        .await?
                    }
                    Task::Export(kind, out) => {
                        job.out = out;
                        operate(
                            &p,
                            &job,
                            &Engine::detect().await?,
                            &[],
                            Some(&x(&kind)),
                            Value::Null,
                        )
                        .await?
                    }
                };
                let (issues, logs) = if let Some(path) = reply.data["report"].as_str() {
                    let e = Evidence::read(std::path::Path::new(path))?;
                    (e.issues, serde_json::to_string_pretty(&e.traces)?)
                } else {
                    (vec![], serde_json::to_string_pretty(&reply.data)?)
                };
                Ok::<_, anyhow::Error>(Event::Evidence(Box::new(reply), issues, logs))
            }
            .await;
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    fn monitor(&mut self, p: &Project) {
        let tx = self.sender.clone();
        let ctx = self.ctx.clone();
        let files: Vec<_> = p
            .files
            .keys()
            .map(|r| p.root.join(r))
            .chain(p.external.keys().cloned())
            .collect();
        let paths = files.clone();
        let root = p.root.clone();
        let watch = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res
                && !matches!(ev.kind, notify::EventKind::Access(_))
                && ev.paths.iter().any(|x| {
                    paths.contains(x)
                        || (x.parent() == Some(&root)
                            && (x.extension().is_some_and(|e| {
                                e == "kicad_dru"
                                    || e == "kicad_pro"
                                    || e == "kicad_sch"
                                    || e == "kicad_pcb"
                            }) || x.to_string_lossy().ends_with("-lib-table")))
                })
            {
                let _ = tx.send(Ok(Event::Changed));
                ctx.request_repaint();
            }
        });
        if let Ok(mut watch) = watch {
            let mut dirs = std::collections::BTreeSet::new();
            for path in files {
                if let Some(parent) = path.parent()
                    && dirs.insert(parent.to_owned())
                {
                    let _ = watch.watch(parent, RecursiveMode::NonRecursive);
                }
            }
            self.watch = Some(watch)
        }
    }
    fn poll(&mut self) {
        while let Ok(event) = self.receiver.try_recv() {
            if matches!(event, Ok(Event::Changed)) {
                self.change = Some(Instant::now());
                continue;
            }
            self.busy = None;
            match event {
                Err(e) => {
                    self.status = format!("{e:#}");
                    self.error = true;
                    self.bottom = true;
                }
                Ok(Event::Loaded(p)) => {
                    self.board =
                        p.sch.is_none() || p.source.extension().is_some_and(|e| e == "kicad_pcb");
                    let old = std::mem::take(&mut self.layout);
                    self.layout.mil = old.mil;
                    self.layout.dots = old.dots;
                    self.layout.snap = old.snap;
                    self.layout.contrast = old.contrast;
                    self.layout.grid = old.grid;
                    for layer in &p.rows["layers"] {
                        let l = strval(layer, "name");
                        if l.ends_with(".CrtYd") || l.ends_with(".Fab") {
                            self.layout.hidden.insert(l.to_owned());
                        }
                    }
                    self.layout.tracks = p.rows["geometry"]
                        .iter()
                        .filter(|v| v["type"] == "segment")
                        .count();
                    self.layout.vias = p.rows["geometry"]
                        .iter()
                        .filter(|v| v["type"] == "via")
                        .count();
                    self.candidate = None;
                    self.sheet = 0;
                    self.section = 0;
                    self.layer = "F.Cu".into();
                    self.change = None;
                    self.sel = None;
                    self.canvas.mark = None;
                    self.canvas.reset(None);
                    self.search.clear();
                    self.stale = false;
                    self.issues.clear();
                    self.nets.clear();
                    self.logs.clear();
                    self.output = None;
                    self.assessment = "Not checked".into();
                    self.monitor(&p);
                    self.ctx.send_viewport_cmd(ViewportCommand::Title(format!(
                        "{}   •   PCB Workbench",
                        p.source.file_stem().unwrap().to_string_lossy()
                    )));
                    self.p = Some(p);
                    if self.board && self.bench.is_none() {
                        self.open_layout()
                    } else {
                        self.next_preview = true;
                    }
                }
                Ok(Event::Drawing(d)) => {
                    if !self.next_preview && !self.is_layout() {
                        self.status = if d.verified {
                            "Saved design  ·  Drag to pan, scroll to zoom".into()
                        } else {
                            "Coordinate mapping unavailable. Inspect IDs or open in KiCad.".into()
                        };
                        self.canvas.reset(Some(d))
                    }
                }
                Ok(Event::Nets(n)) => {
                    self.nets = n;
                    self.status = "Logical membership from the KiCad netlist".into()
                }
                Ok(Event::Evidence(r, issues, logs)) => {
                    self.stale |= r.freshness.as_deref() == Some("stale");
                    self.error = r.execution != "completed"
                        || matches!(r.assessment.as_str(), "blocked" | "unsupported");
                    self.output = r.data["report"]
                        .as_str()
                        .map(|s| PathBuf::from(s).parent().unwrap().to_owned())
                        .or_else(|| r.data["dir"].as_str().map(PathBuf::from));
                    if let Some(path) = r.data["candidate"].as_str() {
                        self.candidate = Some(PathBuf::from(path));
                        self.status = format!(
                            "Candidate checks {} • {} findings • source unchanged in Workbench",
                            r.assessment,
                            issues.len()
                        );
                        self.logs = format!(
                            "Candidate file\n{path}\n{}\n{logs}",
                            serde_json::to_string_pretty(&issues).unwrap()
                        );
                        self.error |= r.assessment != "passed";
                        self.bottom = true;
                        continue;
                    }
                    if r.data["requested"]
                        .as_array()
                        .is_some_and(|a| !a.is_empty())
                    {
                        self.assessment = if let Some(requested) = r.data["requested"].as_array()
                            && requested.len() == 1
                        {
                            format!(
                                "{} {}",
                                requested[0].as_str().unwrap_or("Check").to_uppercase(),
                                r.assessment
                            )
                        } else {
                            format!("Checks {}", r.assessment)
                        };
                        self.issues = issues;
                    }
                    self.status = if r.data["measurements"].is_object() {
                        format!("Simulation {}  ·  assertions {}", r.execution, r.assessment)
                    } else if self.error {
                        r.data["limitations"]
                            .as_array()
                            .and_then(|a| a.last())
                            .and_then(Value::as_str)
                            .unwrap_or(&r.execution)
                            .into()
                    } else if r.data["requested"]
                        .as_array()
                        .is_some_and(|a| !a.is_empty())
                    {
                        format!("{}  ·  {}", self.assessment, r.data["checks"])
                    } else {
                        "Export complete".into()
                    };
                    self.logs = logs;
                    self.bottom = true;
                }
                _ => (),
            }
        }
        if let Some(t) = self.change {
            if t.elapsed() >= Duration::from_millis(300) {
                self.change = None;
                self.stale = true;
                self.status = "Saved files changed. Reload before checking or exporting.".into();
                self.canvas.mark = None;
            } else {
                self.ctx.request_repaint_after(Duration::from_millis(310))
            }
        }
        if self.next_preview && self.busy.is_none() {
            self.next_preview = false;
            self.start(Task::Preview)
        }
    }
    fn preview(&mut self, board: bool, sheet: usize) {
        self.layout.native = false;
        self.sheet = sheet;
        self.board = board;
        self.canvas.mark = None;
        self.canvas.reset(None);
        self.start(Task::Preview)
    }
    fn select(&mut self, v: Value) {
        let Some(p) = self.p.clone() else { return };
        let doc = strval(&v, "document");
        let board = doc.ends_with(".kicad_pcb");
        let page = p.rows["sheets"]
            .iter()
            .position(|s| s["sheet"] == v["sheet"])
            .unwrap_or(self.sheet);
        if !doc.is_empty() && (self.board != board || page != self.sheet) {
            if board {
                self.open_layout()
            } else {
                self.preview(board, page)
            }
        }
        self.canvas.mark = if self.stale { None } else { position(&v) };
        if self.is_layout() {
            self.layout.props = true;
            self.left = true;
            if let Some(point) = position(&v) {
                self.layout.center = point;
                self.layout.fit = false;
                self.layout.zoom = self.layout.zoom.max(12.);
            }
        }
        self.sel = Some(v);
        self.right = true;
    }
    fn editor(&mut self) {
        let Some(p) = &self.p else { return };
        let result = || -> anyhow::Result<()> {
            let exe = locate(false)
                .ok_or_else(|| anyhow::anyhow!("Set KICAD_CLI to your KiCad installation"))?;
            let name = if self.board { "pcbnew" } else { "eeschema" };
            let input = if self.board {
                p.pcb.as_ref()
            } else {
                p.sch.as_ref()
            }
            .unwrap();
            std::process::Command::new(
                exe.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX)),
            )
            .arg(p.root.join(input))
            .spawn()?;
            Ok(())
        };
        if let Err(e) = result() {
            self.status = e.to_string();
            self.error = true
        }
    }
}
impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll();
        self.panels(ctx);
        if let Some(mut v) = self.verify.take() {
            v.update(ctx, self);
            self.verify = Some(v)
        }
        if let Some(mut b) = self.bench.take() {
            b.update(ctx, self);
            self.bench = Some(b)
        }
    }
    fn save(&mut self, s: &mut dyn eframe::Storage) {
        for (k, v) in [
            ("left", self.left),
            ("right", self.right),
            ("bottom", self.bottom),
            ("dark", self.dark),
        ] {
            s.set_string(k, v.to_string())
        }
    }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.cancel.stop()
    }
}
fn main() -> eframe::Result {
    let start = Instant::now();
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    let test = std::env::var_os("PCB_GUI_VALIDATE").is_some()
        || std::env::var_os("PCB_GUI_BENCH").is_some();
    let opts = eframe::NativeOptions {
        persist_window: !test,
        viewport: ViewportBuilder::default()
            .with_active(!test)
            .with_inner_size([1440., 880.])
            .with_min_inner_size([860., 560.]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        if test {
            "Workbench validation"
        } else {
            "PCB Workbench"
        },
        opts,
        Box::new(move |cc| Ok(Box::new(App::new(cc, path, start)))),
    )
}
