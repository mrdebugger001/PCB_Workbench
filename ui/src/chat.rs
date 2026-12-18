//! Native agent panel. One channel per turn makes late results disposable on switch.
use super::*;
use tokio::sync::mpsc as channel;
use workbench_agent::{self as agent, Event as Update, Mode, Models, Provider, Request};

#[derive(Default)]
pub struct Message {
    pub question: String,
    pub body: String,
    pub decision: Value,
    pub receipts: Vec<Value>,
    pub links: Vec<(String, String)>,
    pub net: String,
    pub failed: bool,
    historical: bool,
    source: String,
    action: String,
    report: Option<PathBuf>,
}

struct Flight {
    updates: channel::Receiver<Update>,
    cancel: Cancel,
    since: Instant,
    progress: String,
}

pub struct Chat {
    pub open: bool,
    pub text: String,
    pub mode: Mode,
    pub provider: Provider,
    pub messages: Vec<Message>,
    pub focus: bool,
    active: Option<Flight>,
    models: Models,
    badge: String,
    last_net: String,
    history: Option<mpsc::Receiver<Vec<Value>>>,
    writer: mpsc::Sender<(PathBuf, Value)>,
    file: Option<PathBuf>,
}
impl Default for Chat {
    fn default() -> Self {
        let (writer, output) = mpsc::channel::<(PathBuf, Value)>();
        std::thread::spawn(move || {
            while let Ok((path, data)) = output.recv() {
                if let Err(e) = write_json(&path, &data) {
                    eprintln!("Chat history unavailable: {e}")
                }
            }
        });
        Self {
            open: true,
            text: String::new(),
            mode: Mode::Diagnose,
            provider: Provider::Fedora,
            messages: vec![],
            focus: false,
            active: None,
            models: Models::default(),
            badge: "Not tested".into(),
            last_net: String::new(),
            history: None,
            writer,
            file: None,
        }
    }
}
impl Chat {
    pub fn busy(&self) -> bool {
        self.active.is_some()
    }
    pub fn progress(&self) -> Option<&str> {
        self.active.as_ref().map(|a| a.progress.as_str())
    }
    pub fn stop(&mut self) {
        if let Some(task) = &mut self.active {
            task.cancel.stop();
            task.progress = "Stopping…".into();
        }
    }
    pub fn detach(&mut self) {
        self.stop();
        if self.active.take().is_some()
            && let Some(last) = self.messages.last_mut()
        {
            last.body = "Stopped · project changed".into();
            last.failed = true;
        }
    }
    pub fn bind(&mut self, p: &Project, rt: &tokio::runtime::Runtime) {
        self.detach();
        self.messages.clear();
        self.last_net.clear();
        self.text.clear();
        let path = cache_dir()
            .join("chat-v1")
            .join(&p.id)
            .join(format!("{}.json", p.revision));
        self.file = Some(path.clone());
        let (tx, rx) = mpsc::channel();
        self.history = Some(rx);
        rt.spawn_blocking(move || {
            let rows = bounded(&path, 2 << 20)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default();
            let _ = tx.send(rows);
        });
    }
    fn save(&self) {
        if let Some(file) = self.file.clone() {
            let rows: Vec<_> = self
                .messages
                .iter()
                .rev()
                .take(16)
                .rev()
                .map(|m| {
                    json!({
                        "question":m.question,"body":m.body,"receipts":m.receipts,"source":m.source,
                        "action":m.action,"decision":m.decision,"net":m.net,"failed":m.failed
                    })
                })
                .collect();
            let _ = self.writer.send((file, Value::Array(rows)));
        }
    }
}
impl App {
    pub fn send_chat(&mut self, test: bool) {
        if self.chat.busy() || (!test && (self.stale || self.chat.text.trim().is_empty())) {
            return;
        }
        let text = if test {
            "Test model".into()
        } else {
            std::mem::take(&mut self.chat.text).trim().to_owned()
        };
        let net = if self.layout.net.is_empty() {
            self.chat.last_net.clone()
        } else {
            self.layout.net.clone()
        };
        let request = Request {
            text: text.clone(),
            net,
            selected: self.sel.clone(),
            finding_report: self.finding_report.clone(),
            staged: self.layout.additions.clone(),
            mode: self.chat.mode,
            profile: if self.strict_checks {
                CheckProfile::Strict
            } else {
                CheckProfile::Project
            },
            provider: self.chat.provider,
            test,
        };
        let (tx, updates) = channel::channel(24);
        let cancel = Cancel::default();
        self.chat.active = Some(Flight {
            updates,
            cancel: cancel.clone(),
            since: Instant::now(),
            progress: "Preparing local request…".into(),
        });
        self.chat.messages.push(Message {
            question: text,
            source: self.chat.provider.title().into(),
            ..Default::default()
        });
        if self.chat.messages.len() > 32 {
            self.chat.messages.remove(0);
        }
        let models = self.chat.models.clone();
        let p = self.p.clone();
        let scheduler = self.scheduler.clone();
        let ctx = self.ctx.clone();
        self.runtime.spawn(async move {
            let outcome = agent::run(models, scheduler, p, request, cancel, tx.clone()).await;
            let _ = tx.send(Update::Done(outcome.map(Box::new))).await;
            ctx.request_repaint();
        });
    }
    pub fn locate_chat(&mut self, net: &str, id: &str) {
        if self.stale {
            return;
        }
        if let Some(p) = self.p.clone() {
            if !net.is_empty() {
                self.open_layout();
                self.layout.set_net(&p, net);
                self.layout.fit_net = true;
                self.layout.fit = true;
            }
            if let Ok(item) = p.item(id) {
                let item = item.clone();
                if item["document"]
                    .as_str()
                    .is_some_and(|v| v.ends_with(".kicad_pcb"))
                {
                    self.open_layout();
                }
                self.select(item);
            }
        }
    }
    pub fn poll_chat(&mut self, ctx: &Context) {
        if let Some(rx) = &self.chat.history {
            match rx.try_recv() {
                Ok(rows) => {
                    if self.chat.messages.is_empty() {
                        for m in rows.iter().take(16) {
                            self.chat.messages.push(Message {
                                question: strval(m, "question").into(),
                                body: strval(m, "body").into(),
                                source: strval(m, "source").into(),
                                action: strval(m, "action").into(),
                                decision: m["decision"].clone(),
                                receipts: m["receipts"].as_array().cloned().unwrap_or_default(),
                                net: strval(m, "net").into(),
                                historical: true,
                                failed: m["failed"] == true,
                                ..Default::default()
                            });
                        }
                    }
                    self.chat.history = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100))
                }
                _ => self.chat.history = None,
            }
        }
        if self.stale {
            self.chat.detach()
        }
        while let Some(task) = self.chat.active.as_mut() {
            ctx.request_repaint_after(Duration::from_millis(60));
            let message = self.chat.messages.last_mut().unwrap();
            let update = match task.updates.try_recv() {
                Ok(u) => u,
                Err(channel::error::TryRecvError::Empty) => break,
                Err(_) => Update::Done(Err(anyhow::anyhow!("Worker interrupted"))),
            };
            match update {
                Update::Progress(v) => task.progress = v,
                Update::Decision(action, v) => {
                    message.action = action;
                    message.decision = v;
                    self.chat.badge = if self.chat.provider == Provider::Guided {
                        "Offline"
                    } else {
                        "Connected"
                    }
                    .into();
                }
                Update::Receipt(v) => message.receipts.push(v),
                Update::Done(result) => {
                    let stopped = task.cancel.stopped();
                    self.chat.active = None;
                    if stopped {
                        message.failed = true;
                        message.body = "Stopped. No further steps will run.".into();
                        self.chat.badge = "Idle".into();
                    } else {
                        match result {
                            Err(e) => {
                                message.failed = true;
                                message.body = format!("{e:#}");
                                if message.decision.is_null()
                                    && (message.body.contains("Ollama")
                                        || message.body.contains("PCB_TRAINING_ROOT")
                                        || message.body.contains("adapter")
                                        || message.body.contains("CUDA")
                                        || message.body.contains("worker")
                                        || message.question == "Test model")
                                {
                                    self.chat.badge = "Unavailable".into();
                                }
                            }
                            Ok(mut answer) => {
                                message.body = answer.text;
                                message.links = answer.links;
                                message.net = answer.net;
                                if !message.net.is_empty() {
                                    self.chat.last_net = message.net.clone();
                                    if let Some(p) = &self.p
                                        && self.layout.tool == layout::Tool::Select
                                    {
                                        self.layout.set_net(p, &message.net);
                                    }
                                }
                                if let Some(label) = answer.label
                                    && self.layout.additions.is_empty()
                                {
                                    self.layout.additions.push(label);
                                    self.layout.redo.clear();
                                }
                                if let Some(r) = answer.report.take() {
                                    message.report = r.data["report"].as_str().map(PathBuf::from);
                                    let issues = r.data["issues"]["items"]
                                        .as_array()
                                        .cloned()
                                        .unwrap_or_default();
                                    let logs =
                                        serde_json::to_string_pretty(&message.receipts).unwrap();
                                    self.apply_evidence(&r, issues, logs);
                                }
                            }
                        }
                    }
                    self.chat.save();
                }
            }
        }
    }

    pub fn chat_panel(&mut self, ctx: &Context) {
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::J)) {
            self.chat.open = true;
            self.chat.focus = true;
        }
        if !self.chat.open {
            return;
        }
        let busy = self.chat.busy();
        if busy && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Period)) {
            self.chat.stop()
        }
        let available = ctx.available_rect().width();
        let max_width = (available * 0.48).clamp(310., 540.);
        SidePanel::right("agent-panel")
            .default_width(382.)
            .width_range(300.0..=max_width)
            .frame(
                Frame::new()
                    .inner_margin(12)
                    .fill(ctx.style().visuals.panel_fill),
            )
            .show(ctx, |ui| {
                self.agent_contents(ui);
            });
    }

    fn agent_contents(&mut self, ui: &mut Ui) {
        let busy = self.chat.busy();
        let mut send = false;
        let mut locate = None;
        let mut retry = None;
        let mut show_report = None;
        let accent = if self.dark {
            Color32::from_rgb(104, 210, 209)
        } else {
            Color32::from_rgb(0, 108, 122)
        };
        let mut test = self.agent_header(ui, accent, busy);
        let height = (ui.available_height() - 126.).max(62.);
        ScrollArea::vertical()
            .id_salt("chat-messages")
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .max_height(height)
            .show(ui, |ui| {
                ui.set_min_height(height - 3.);
                self.prompt_examples(ui);
                for (index, m) in self.chat.messages.iter().enumerate() {
                    let response = ui.push_id(index, |ui| m.show(ui, accent, self.stale, busy));
                    match response.inner {
                        Some(Link::Locate(net, id)) => locate = Some((net, id)),
                        Some(Link::Retry(q)) => retry = Some(q),
                        Some(Link::Report(path)) => show_report = Some(path),
                        None => {}
                    }
                }
                if let Some(task) = &self.chat.active {
                    ui.horizontal_wrapped(|ui| {
                        ui.spinner();
                        ui.label(format!(
                            "{}  ·  {:.1}s",
                            task.progress,
                            task.since.elapsed().as_secs_f32()
                        ));
                    });
                }
            });
        ui.separator();
        if let Some(selected) = &self.sel
            && (selected["rule"].is_string() || selected["reference"].is_string())
        {
            let label = selected["rule"]
                .as_str()
                .or(selected["reference"].as_str())
                .unwrap_or("")
                .to_owned();
            ui.horizontal(|ui| {
                ui.small("Selection");
                ui.colored_label(accent, label);
                if ui.small_button("×").clicked() {
                    self.sel = None;
                }
            });
        } else if !self.layout.net.is_empty() {
            ui.horizontal(|ui| {
                ui.small("Net");
                ui.colored_label(accent, &self.layout.net);
                if ui.small_button("×").clicked()
                    && let Some(p) = &self.p
                {
                    self.layout.set_net(p, "");
                    self.chat.last_net.clear();
                }
            });
        } else if self.stale {
            ui.colored_label(ui.visuals().warn_fg_color, "Reload the changed design.");
        }
        let id = ui.id().with("composer");
        if ui.memory(|m| m.has_focus(id))
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
        {
            send = !busy;
        }
        let edit = ScrollArea::vertical()
            .id_salt("chat-input")
            .max_height(48.)
            .show(ui, |ui| {
                ui.add(
                    TextEdit::multiline(&mut self.chat.text)
                        .id(id)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .char_limit(1200)
                        .hint_text("Ask about this design…"),
                )
            })
            .inner;
        if self.chat.focus {
            edit.request_focus();
            self.chat.focus = false;
        }
        ui.horizontal(|ui| {
            ui.small("Enter to send  ·  Shift+Enter for a line");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if busy {
                    if ui.button("Stop").on_hover_text("Ctrl+. to stop").clicked() {
                        self.chat.stop()
                    }
                } else if ui
                    .add_enabled(
                        !self.stale && !self.chat.text.trim().is_empty(),
                        Button::new(RichText::new("Send").strong().color(Color32::WHITE))
                            .fill(Color32::from_rgb(34, 94, 199)),
                    )
                    .clicked()
                {
                    send = true;
                }
            });
        });
        if let Some(q) = retry {
            if q == "Test model" {
                test = true
            } else {
                self.chat.text = q;
                send = true;
            }
        }
        if send || test {
            self.send_chat(test)
        }
        if let Some((net, id)) = locate {
            self.locate_chat(&net, &id)
        }
        if let Some(path) = show_report {
            self.start(Task::Report(path));
        }
    }

    fn agent_header(&mut self, ui: &mut Ui, accent: Color32, busy: bool) -> bool {
        let mut test = false;
        ui.spacing_mut().item_spacing.y = 6.;
        ui.horizontal(|ui| {
            ui.heading("Agent");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("×").on_hover_text("Hide Agent").clicked() {
                    self.chat.open = false;
                }
                if ui
                    .add_enabled(!busy, Button::new("New chat"))
                    .on_hover_text("Clear this revision’s local transcript")
                    .clicked()
                {
                    self.chat.history = None;
                    self.chat.messages.clear();
                    self.chat.last_net.clear();
                    self.chat.text.clear();
                    self.chat.save();
                }
                if self.p.is_some()
                    && ui
                        .button(if self.is_layout() {
                            "Layers"
                        } else {
                            "Inspector"
                        })
                        .clicked()
                {
                    self.right = true;
                    self.chat.open = false;
                }
            });
        });
        if let Some(p) = &self.p {
            let file = p.source.file_stem().unwrap_or_default().to_string_lossy();
            ui.add(
                Label::new(
                    RichText::new(format!(
                        "{file}   /   {}   ·   {}",
                        &p.revision[..8],
                        if self.stale { "Stale" } else { "Saved" }
                    ))
                    .small()
                    .weak(),
                )
                .truncate(),
            );
        } else if ui.link("Open a KiCad project").clicked() {
            self.pick()
        }
        ui.separator();
        ui.horizontal(|ui| {
            let old = self.chat.provider;
            ui.add_enabled_ui(!busy, |ui| {
                ComboBox::from_id_salt("provider")
                    .selected_text(self.chat.provider.title())
                    .width(165.)
                    .show_ui(ui, |ui| {
                        for provider in [Provider::Fedora, Provider::Ollama, Provider::Guided] {
                            ui.selectable_value(
                                &mut self.chat.provider,
                                provider,
                                provider.title(),
                            );
                        }
                    });
            });
            if old != self.chat.provider {
                self.chat.badge = if self.chat.provider == Provider::Guided {
                    "Offline"
                } else {
                    "Not tested"
                }
                .into();
                let models = self.chat.models.clone();
                self.runtime.spawn(async move {
                    models.unload().await;
                });
            }
            ui.label(
                RichText::new(&self.chat.badge)
                    .color(if self.chat.badge == "Connected" {
                        accent
                    } else {
                        ui.visuals().weak_text_color()
                    })
                    .small(),
            );
        });
        ui.horizontal_wrapped(|ui| {
            ui.weak(RichText::new(self.chat.provider.detail()).small());
            if self.chat.provider != Provider::Guided
                && ui
                    .add_enabled(!busy, Button::new("Test model").small())
                    .clicked()
            {
                test = true;
            }
        });
        ui.horizontal_wrapped(|ui| {
            for mode in [Mode::Ask, Mode::Diagnose, Mode::Build] {
                ui.selectable_value(&mut self.chat.mode, mode, format!("{mode:?}"));
            }
            ui.checkbox(&mut self.strict_checks, "Strict");
        });
        ui.separator();
        test
    }

    fn prompt_examples(&mut self, ui: &mut Ui) {
        if self.chat.messages.is_empty() {
            ui.add_space(16.);
            ui.label(RichText::new("What should we inspect?").size(17.).strong());
            ui.label(match self.chat.mode {
                Mode::Ask => "Explore saved objects and net assignments.",
                Mode::Diagnose => "Inspect a net or run real KiCad checks on saved files.",
                Mode::Build => {
                    "Check staged additions in an isolated copy. Originals stay unchanged."
                }
            });
            ui.add_space(6.);
            if let Some(p) = &self.p {
                let net = p.rows["board_nets"]
                    .iter()
                    .filter_map(|n| n["name"].as_str())
                    .find(|n| n.contains("OUT"))
                    .or_else(|| {
                        p.rows["board_nets"]
                            .iter()
                            .filter_map(|n| n["name"].as_str())
                            .find(|n| !n.is_empty())
                    });
                let mut prompts = vec!["Summarize this project".to_owned()];
                if self.chat.mode != Mode::Ask {
                    prompts.push("Check this board".into());
                }
                if let Some(net) = net {
                    prompts.push(format!("Trace {net}"));
                }
                if self.chat.mode == Mode::Build {
                    prompts.push("Check staged changes on a copy".into());
                }
                for q in prompts {
                    if ui
                        .add_sized([ui.available_width(), 31.], Button::new(&q))
                        .clicked()
                    {
                        self.chat.text = q;
                        self.chat.focus = true
                    }
                }
            }
            ui.add_space(8.);
            ui.small("Local action selection · Rust tools supply the evidence. History stays on this computer.");
        }
    }
}

enum Link {
    Locate(String, String),
    Retry(String),
    Report(PathBuf),
}
impl Message {
    fn show(&self, ui: &mut Ui, accent: Color32, stale: bool, busy: bool) -> Option<Link> {
        let mut link = None;

        ui.add_space(5.);
        Frame::new()
            .fill(ui.visuals().faint_bg_color)
            .inner_margin(9)
            .corner_radius(7)
            .show(ui, |ui| {
                ui.set_min_width((ui.available_width() - 2.).max(40.));
                ui.label(RichText::new(&self.question).strong());
            });
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(accent, RichText::new(&self.source).small().strong());
            if self.historical {
                ui.small("History · rerun for current evidence");
            }
        });
        if !self.action.is_empty() {
            ui.collapsing(RichText::new(&self.action).small(), |ui| {
                ui.add(
                    Label::new(
                        RichText::new(serde_json::to_string_pretty(&self.decision).unwrap())
                            .monospace()
                            .size(11.),
                    )
                    .wrap(),
                );
            });
        }
        for (i, v) in self.receipts.iter().enumerate() {
            let label = format!(
                "{}   ·   {}   ·   {} ms",
                strval(v, "tool"),
                if v["assessment"] == "not_run" {
                    strval(v, "execution")
                } else {
                    strval(v, "assessment")
                },
                v["ms"]
            );
            ui.push_id(i, |ui| {
                ui.collapsing(label, |ui| {
                    ui.add(
                        Label::new(
                            RichText::new(serde_json::to_string_pretty(v).unwrap())
                                .monospace()
                                .size(11.),
                        )
                        .wrap(),
                    );
                });
            });
        }
        if !self.body.is_empty() {
            ui.add(
                Label::new(RichText::new(&self.body).color(if self.failed {
                    ui.visuals().warn_fg_color
                } else {
                    ui.visuals().text_color()
                }))
                .wrap(),
            );
        }
        if !self.historical && !stale {
            ui.horizontal_wrapped(|ui| {
                if !self.net.is_empty() && ui.link(format!("Show {}", self.net)).clicked() {
                    link = Some(Link::Locate(self.net.clone(), String::new()))
                }
                for (label, id) in &self.links {
                    if ui.link(label).on_hover_text(id).clicked() {
                        link = Some(Link::Locate(self.net.clone(), id.clone()))
                    }
                }
                if let Some(report) = &self.report
                    && ui
                        .link("Problems")
                        .on_hover_text(report.display().to_string())
                        .clicked()
                {
                    link = Some(Link::Report(report.clone()));
                }
            });
        }
        if (self.failed || self.historical) && !busy && ui.small_button("Retry").clicked() {
            link = Some(Link::Retry(self.question.clone()));
        }

        link
    }
}
