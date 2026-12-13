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
        let data = json!({"passed":outcome.is_ok(),"error":outcome.err().map(|e|e.to_string()),"phase":self.phase,"elapsed_ms":self.start.elapsed().as_millis(),"status":app.status,"checks":app.assessment,"nets":app.nets.len(),"revision":app.p.as_ref().map(|p|&p.revision),"sheet_index":self.page,"vias":app.layout.vias,"tracks":app.layout.tracks});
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
}
