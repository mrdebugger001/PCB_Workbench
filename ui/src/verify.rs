//! Optional desktop integration test. Uses the same actions, background jobs,
//! renderer and frame readback path as a normal session. Never edits inputs.
use super::*;
pub struct Verify {
    file: PathBuf,
    phase: u8,
    start: Instant,
    page: usize,
}
impl Verify {
    pub fn new() -> Option<Self> {
        Some(Self {
            file: std::env::var_os("PCB_GUI_VALIDATE")?.into(),
            phase: 0,
            start: Instant::now(),
            page: 0,
        })
    }
    pub fn update(&mut self, ctx: &Context, app: &mut App) {
        if self.phase == 99 {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        let outcome = self.step(ctx, app);
        if let Ok(false) = outcome {
            return;
        }
        let mut data = json!({"passed":outcome.is_ok(),"error":outcome.err().map(|e|e.to_string()),"phase":self.phase,"elapsed_ms":self.start.elapsed().as_millis(),"status":app.status,"checks":app.assessment,"nets":app.nets.len(),"revision":app.p.as_ref().map(|p|&p.revision),"sheet_index":self.page,"vias":app.layout.vias,"tracks":app.layout.tracks});
        if std::env::var_os("PCB_GUI_CHAT").is_some() {
            data["groups"] = json!(app.problems.groups);
            data["overlay"] = json!(app.problems.overlay);
            data["verified_fix"] = json!(app.problems.verified);
            data["selected"] = json!(app.sel);
            data["turns"]=json!(app.chat.messages.iter().map(|m|json!({"question":m.question,"failed":m.failed,"decision":m.decision,"answer":m.body,"receipts":m.receipts,"net":m.net,"links":m.links})).collect::<Vec<_>>());
        }
        let _ = write_json(&self.file, &data);
        self.phase = 99;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
    fn step(&mut self, ctx: &Context, app: &mut App) -> anyhow::Result<bool> {
        anyhow::ensure!(!app.error, "{}", app.status);
        anyhow::ensure!(self.start.elapsed().as_secs() < 210, "desktop timeout");
        if app.busy.is_some() {
            return Ok(false);
        }
        let Some(p) = app.p.clone() else {
            return Ok(false);
        };
        anyhow::ensure!(!app.stale, "Source changed");
        if let Ok(provider) = std::env::var("PCB_GUI_CHAT")
            && !matches!(self.phase, 6 | 7)
        {
            return self.chat_step(app, &provider);
        }
        match self.phase {
            0 if app.canvas.ready() => {
                self.page = if let Some(page) = std::env::var_os("PCB_GUI_PAGE") {
                    p.rows["sheets"]
                        .iter()
                        .position(|v| v["page"] == page.to_string_lossy().as_ref())
                        .ok_or_else(|| anyhow::anyhow!("missing page"))?
                } else {
                    p.rows["sheets"].len() - 1
                };
                app.preview(false, self.page);
                self.phase = 1;
            }
            1 if app.canvas.ready() => {
                anyhow::ensure!(
                    app.canvas.drawing.as_ref().is_some_and(|d| d.verified),
                    "unverified schematic"
                );
                app.preview(true, self.page);
                self.phase = 2;
            }
            2 if app.canvas.ready() => {
                anyhow::ensure!(
                    app.canvas.drawing.as_ref().is_some_and(|d| d.verified),
                    "unverified PCB plot"
                );
                app.open_layout();
                app.left = true;
                app.right = true;
                app.bottom = false;
                app.layout.props = true;
                let pad = p.rows["pads"]
                    .iter()
                    .find(|v| !strval(v, "board_net").is_empty())
                    .ok_or_else(|| anyhow::anyhow!("no test pad"))?;
                app.sel = Some(pad.clone());
                app.layout.set_net(&p, strval(pad, "board_net"));
                anyhow::ensure!(app.layout.trace.is_some(), "net trace failed");
                app.layout.hidden.insert("B.Cu".into());
                app.tool(layout::Tool::Measure);
                let a = coordinates(pad).unwrap();
                let b = [a[0] + 3_000_000, a[1] + 4_000_000];
                for q in [a, b] {
                    app.layout.click(&p, "F.Cu", q)?
                }
                anyhow::ensure!(
                    app.layout.ruler == Some((a, b)) && layout::distance(a, b) == 5.,
                    "ruler failed"
                );
                app.tool(layout::Tool::Track);
                for q in [a, b] {
                    app.layout.click(&p, "F.Cu", q)?
                }
                app.layout.undo(false);
                anyhow::ensure!(app.layout.additions.is_empty(), "undo failed");
                app.layout.undo(true);
                anyhow::ensure!(app.layout.additions.len() == 1, "redo failed");
                app.layout.undo(false);
                self.phase = 3;
            }
            3 => {
                app.layout.set_net(&p, "");
                app.layout.hidden.clear();
                app.layout.ruler = None;
                app.tool(layout::Tool::Select);
                app.start(Task::Nets);
                self.phase = 4;
            }
            4 => {
                anyhow::ensure!(!app.nets.is_empty(), "empty netlist");
                app.start(Task::Checks);
                self.phase = 5;
            }
            5 => {
                anyhow::ensure!(app.assessment == "Checks passed", "{}", app.assessment);
                app.bottom = false;
                app.layout.fit = true;
                if std::env::var_os("PCB_GUI_REVIEW_TWIN").is_some() {
                    let template =
                        serde_json::from_str(include_str!("../../examples/twin-label.json"))?;
                    let label = twin::plan(&p, template)?;
                    app.layout.additions.clone_from(&label.additions);
                    app.start(Task::Review(label, self.file.with_extension("review")));
                    self.phase = 8;
                } else {
                    self.phase = 6;
                }
            }
            8 => {
                anyhow::ensure!(
                    app.candidate.as_ref().is_some_and(|path| path.is_file())
                        && app.status.contains("0 resolved")
                        && app.status.contains("0 new")
                        && app.logs.contains("baseline")
                        && app.layout.additions.len() == 1
                        && p.fresh(),
                    "candidate comparison failed: {}",
                    app.status
                );
                self.phase = 6;
            }
            6 => {
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
                self.phase = 7;
            }
            7 => {
                if let Some(im) = ctx.input(|i| {
                    i.events.iter().find_map(|e| {
                        if let eframe::egui::Event::Screenshot { image, .. } = e {
                            Some(image.clone())
                        } else {
                            None
                        }
                    })
                }) {
                    let mut pix =
                        resvg::tiny_skia::Pixmap::new(im.width() as u32, im.height() as u32)
                            .unwrap();
                    for (rgba, c) in pix
                        .data_mut()
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(&im.pixels)
                    {
                        rgba.copy_from_slice(&c.to_array())
                    }
                    pix.save_png(self.file.with_extension("png"))?;
                    return Ok(true);
                }
            }
            _ => {}
        }
        Ok(false)
    }

    fn chat_step(&mut self, app: &mut App, provider: &str) -> anyhow::Result<bool> {
        use workbench_agent::Provider;
        if self.phase == 13
            && app
                .chat
                .progress()
                .is_some_and(|s| s.starts_with("DeepSeek") || s.starts_with("Running"))
        {
            app.chat.stop();
            self.phase = 14;
        }
        if app.chat.busy() {
            return Ok(false);
        }
        match self.phase {
            0 if app.canvas.ready() || app.is_layout() => {
                app.open_layout();
                app.chat.provider = match provider {
                    "fedora" => Provider::Fedora,
                    "guided" => Provider::Guided,
                    "ollama" => Provider::Ollama,
                    _ => anyhow::bail!("Unknown provider"),
                };
                if std::env::var_os("PCB_GUI_REPAIR").is_some() {
                    app.start(Task::Checks);
                    self.phase = 23;
                } else if std::env::var_os("PCB_GUI_OFFLINE").is_some() {
                    app.send_chat(true);
                    self.phase = 19;
                } else if std::env::var_os("PCB_GUI_EXPLAIN").is_some() {
                    app.start(Task::Checks);
                    self.phase = 21;
                } else if std::env::var_os("PCB_GUI_MISSING").is_some() {
                    app.chat.text =
                        "Why is /OUT1 disconnected? Show me both ends and check the schematic too."
                            .into();
                    app.send_chat(false);
                    self.phase = 18;
                } else if std::env::var_os("PCB_GUI_PROBE").is_some() {
                    app.send_chat(true);
                    self.phase = 16;
                } else if std::env::var_os("PCB_GUI_BUILD").is_some() {
                    app.chat.mode = workbench_agent::Mode::Build;
                    app.chat.text =
                        "Stage the label REV A in an allowed silkscreen area and check the copy."
                            .into();
                    app.send_chat(false);
                    self.phase = 15;
                } else {
                    app.chat.text = "Check this board".into();
                    app.send_chat(false);
                    self.phase = 13;
                }
            }
            13 => anyhow::bail!(
                "No cancellable work: {}",
                app.chat.messages.last().unwrap().body
            ),
            23 => {
                anyhow::ensure!(
                    app.problems.groups.len() == 1 && app.problems.groups[0].segment.is_some(),
                    "No D01 repair suggestion"
                );
                // Direct chat also needs source navigation without prior checks.
                app.problems = Default::default();
                app.issues.clear();
                app.finding_report = None;
                app.chat.mode = workbench_agent::Mode::Build;
                app.chat.text = "Repair /OUT1 on a copy and check it".into();
                app.send_chat(false);
                self.phase = 24;
            }
            24 => {
                let m = app.chat.messages.last().unwrap();
                anyhow::ensure!(
                    app.problems.overlay.is_some()
                        && app.problems.verified
                        && app.problems.groups.len() == 1
                        && app.issues.len() == 1
                        && app.finding_report.as_ref().is_some_and(|f| f.is_file())
                        && m.links.len() == 2
                        && app.candidate.as_ref().is_some_and(|f| f.is_file())
                        && app.layout.additions.is_empty()
                        && app.p.as_ref().unwrap().fresh()
                        && m.receipts[0]["tool"] == "repair_open",
                    "Repair failed: {}",
                    m.body
                );
                app.problems.show = false;
                self.phase = 25;
            }
            25 => {
                app.problems.show = true;
                self.phase = 6;
            }
            19 => {
                let m = app.chat.messages.last().unwrap();
                anyhow::ensure!(
                    m.failed && m.receipts.is_empty(),
                    "Expected an unavailable provider"
                );
                app.start(Task::Checks);
                self.phase = 20;
            }
            20 => {
                anyhow::ensure!(
                    app.assessment == "Checks passed",
                    "Manual checks stopped after model error"
                );
                self.phase = 6;
            }
            21 => {
                let issue = app
                    .issues
                    .iter()
                    .find(|i| i["rule"] == "unconnected_items")
                    .ok_or_else(|| anyhow::anyhow!("Missing finding"))?
                    .clone();
                app.select(issue);
                app.chat.text = "Explain this selected finding unconnected_items".into();
                app.send_chat(false);
                self.phase = 22;
            }
            22 => {
                let m = app.chat.messages.last().unwrap();
                anyhow::ensure!(
                    m.receipts.len() == 1
                        && m.receipts[0]["tool"] == "explain_issue"
                        && m.links.len() == 2
                        && m.body.contains("no copper path"),
                    "Finding explanation failed: {}",
                    m.body
                );
                self.phase = 6;
            }
            18 => {
                let m = app.chat.messages.last().unwrap();
                anyhow::ensure!(
                    m.receipts.len() == 3
                        && m.body
                            .contains("No board pad matches schematic terminal R2.2"),
                    "Missing pad diagnosis failed: {}",
                    m.body
                );
                let _expected = m
                    .links
                    .iter()
                    .find(|(s, _)| s == "Expected R2.2")
                    .ok_or_else(|| anyhow::anyhow!("Expected location missing"))?
                    .1
                    .clone();
                let pin = m
                    .links
                    .iter()
                    .find(|(s, _)| s == "Pin R2.2")
                    .ok_or_else(|| anyhow::anyhow!("Instance link missing"))?
                    .1
                    .clone();
                app.locate_chat("/OUT1", &pin);
                anyhow::ensure!(
                    app.sel.as_ref().unwrap()["id"] == pin && !app.board,
                    "Wrong sheet selection"
                );
                self.phase = 26;
            }
            26 if app.canvas.ready() => {
                let m = app.chat.messages.last().unwrap();
                let expected = m
                    .links
                    .iter()
                    .find(|(s, _)| s == "Expected R2.2")
                    .unwrap()
                    .1
                    .clone();
                app.locate_chat("/OUT1", &expected);
                anyhow::ensure!(
                    app.is_layout()
                        && app.sel.as_ref().unwrap()["position_nm"]
                            == json!([157390000, 101190000])
                        && app.problems.groups[0].issue_keys.len() == 3
                        && app.problems.groups[0].segment.is_none(),
                    "Wrong projected site or P02 group"
                );
                app.layout.fit = true;
                app.layout.fit_net = false;
                self.phase = 6;
            }
            16 => {
                let m = app.chat.messages.last().unwrap();
                anyhow::ensure!(
                    !m.failed && m.decision["choice"] == 1,
                    "Model probe failed: {}",
                    m.body
                );
                app.chat.text = "Check this board".into();
                app.send_chat(false);
                self.phase = 17;
            }
            17 => {
                let m = app.chat.messages.last().unwrap();
                anyhow::ensure!(
                    !m.failed
                        && m.receipts.len() == 1
                        && m.receipts[0]["tool"] == "run_checks"
                        && m.receipts[0]["assessment"] == "passed",
                    "Board check failed: {}",
                    m.body
                );
                self.phase = 6;
            }
            15 => {
                let m = app.chat.messages.last().unwrap();
                anyhow::ensure!(
                    app.candidate.as_ref().is_some_and(|v| v.is_file())
                        && app.layout.additions.len() == 1
                        && m.body.contains("0 new")
                        && m.body.contains("0 resolved"),
                    "Candidate failed: {}",
                    m.body
                );
                self.phase = 6;
            }
            14 => {
                let stopped = app.chat.messages.last().unwrap();
                anyhow::ensure!(
                    stopped.failed && stopped.body.starts_with("Stopped"),
                    "Stop failed"
                );
                app.chat.text = "Trace /RET1".into();
                app.send_chat(false);
                self.phase = 10;
            }
            10 => {
                let message = app.chat.messages.last().unwrap();
                anyhow::ensure!(
                    message.net == "/RET1" && !message.links.is_empty(),
                    "Trace failed: {}",
                    message.body
                );
                let id = message.links[0].1.clone();
                app.locate_chat("/RET1", &id);
                anyhow::ensure!(app.sel.as_ref().unwrap()["id"] == id, "Wrong pad selected");
                app.sel = None;
                app.chat.text = "Trace /OUT1 on the board".into();
                app.send_chat(false);
                self.phase = 11;
            }
            11 => {
                let message = app.chat.messages.last().unwrap();
                anyhow::ensure!(
                    message.net == "/OUT1" && !message.links.is_empty(),
                    "Second trace failed: {}",
                    message.body
                );
                app.chat.text =
                    "Why is /OUT1 disconnected? Show me both ends and check the schematic too."
                        .into();
                app.send_chat(false);
                self.phase = 12;
            }
            12 => {
                let m = app.chat.messages.last().unwrap();
                anyhow::ensure!(
                    m.receipts.len() == 3 && m.body.contains("copper gap"),
                    "Gap diagnosis failed: {}",
                    m.body
                );
                let track = m
                    .links
                    .iter()
                    .find(|(label, _)| label == "F.Cu track" || label == "TP2.1")
                    .ok_or_else(|| anyhow::anyhow!("Missing adjacent DRC endpoint link"))?
                    .1
                    .clone();
                let id = m
                    .links
                    .iter()
                    .find(|(name, _)| name == "R2.2")
                    .unwrap()
                    .1
                    .clone();
                app.locate_chat("/OUT1", &track);
                anyhow::ensure!(
                    app.sel.as_ref().unwrap()["id"] == track,
                    "Wrong adjacent copper item selected"
                );
                app.locate_chat("/OUT1", &id);
                anyhow::ensure!(app.sel.as_ref().unwrap()["id"] == id, "Wrong pad selected");
                app.layout.fit = true;
                app.layout.fit_net = false;
                self.phase = 6;
            }
            _ => {}
        }
        Ok(false)
    }
}
