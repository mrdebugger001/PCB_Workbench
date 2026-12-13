//! Opt-in release benchmark. Request two frame readbacks, then pan the cached view.
use super::*;
pub struct Bench {
    start: Instant,
    file: PathBuf,
    project: bool,
    phase: u8,
    first: u128,
    ready: u128,
    last: Instant,
    frames: Vec<f64>,
}
impl Bench {
    pub fn new(start: Instant, project: bool) -> Option<Self> {
        let file = PathBuf::from(std::env::var_os("PCB_GUI_BENCH")?);
        Some(Self {
            start,
            file,
            project,
            phase: 0,
            first: 0,
            ready: 0,
            last: start,
            frames: vec![],
        })
    }
    pub fn update(&mut self, ctx: &Context, app: &mut App) {
        let shot = ctx.input(|i| {
            i.events.iter().find_map(|e| {
                if let EventKind::Screenshot { image, .. } = e {
                    Some(image.clone())
                } else {
                    None
                }
            })
        });
        let now = Instant::now();
        let ms = now.duration_since(self.start).as_millis();
        if ms > 90000 {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        match self.phase {
            0 => {
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
                self.phase = 1;
            }
            1 if shot.is_some() => {
                self.first = ms;
                self.phase = 2;
                ctx.request_repaint();
            }
            2 if !self.project || app.canvas.ready() || app.error => {
                self.ready = ms;
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
                self.phase = 3;
            }
            3 if shot.is_some() => {
                let im = shot.unwrap();
                let mut pix =
                    resvg::tiny_skia::Pixmap::new(im.width() as u32, im.height() as u32).unwrap();
                for (rgba, c) in pix
                    .data_mut()
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(&im.pixels)
                {
                    rgba.copy_from_slice(&c.to_array())
                }
                let _ = pix.save_png(self.file.with_extension("png"));
                self.phase = 4;
                self.last = Instant::now();
                ctx.request_repaint();
            }
            4 => {
                if self.project && self.frames.len() < 120 {
                    self.frames
                        .push(now.duration_since(self.last).as_secs_f64() * 1000.);
                    self.last = now;
                    app.canvas.nudge();
                    ctx.request_repaint();
                    return;
                }
                let data = json!({"first_readback_ms":self.first,"preview_ready_ms":self.ready,"cached_pan_intervals_ms":self.frames,"error":app.error,"status":app.status});
                let _ = write_json(&self.file, &data);
                self.phase = 5;
                self.last = Instant::now();
                let close = ctx.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(10));
                    close.send_viewport_cmd(ViewportCommand::Close);
                    close.request_repaint();
                });
            }
            _ => {}
        }
    }
}
use eframe::egui::Event as EventKind;
