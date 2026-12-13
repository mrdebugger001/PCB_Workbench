use anyhow::{Context as _, Result};
use eframe::egui::*;
use resvg::{tiny_skia, usvg};
use serde_json::Value;
use std::{
    sync::{
        Arc,
        mpsc::{self, Receiver, SyncSender},
    },
    time::Duration,
};
use workbench_core::Project;

pub fn nm(v: &Value) -> Option<Pos2> {
    Some(pos2(
        v[0].as_i64()? as f32 / 1e6,
        v[1].as_i64()? as f32 / 1e6,
    ))
}
pub fn position(v: &Value) -> Option<Pos2> {
    nm(&v["position_nm"])
        .or_else(|| nm(&v["start_nm"]))
        .or_else(|| {
            let p = &v["items"][0]["pos"];
            Some(pos2(p["x"].as_f64()? as f32, p["y"].as_f64()? as f32))
        })
}
pub struct Drawing {
    tree: usvg::Tree,
    pub fit: Rect,
    pub verified: bool,
}
impl Drawing {
    pub fn load(
        bytes: &[u8],
        p: &Project,
        board: bool,
        sheet: &str,
        version: &str,
    ) -> Result<Self> {
        let mut opt = usvg::Options {
            dpi: 25.4,
            ..Default::default()
        };
        opt.image_href_resolver.resolve_string = Box::new(|_, _| None);
        let tree = usvg::Tree::from_data(bytes, &opt)?;
        let header = std::str::from_utf8(&bytes[..bytes.len().min(1800)]).unwrap_or("");
        let attr = |name: &str| {
            header
                .split_once(name)
                .and_then(|(_, tail)| tail.split('"').next())
        };
        let vb = attr("viewBox=\"")
            .unwrap_or("")
            .split_whitespace()
            .filter_map(|s| s.parse::<f32>().ok())
            .collect::<Vec<_>>();
        let size = tree.size();
        let verified = version == "10.0.8"
            && vb.len() == 4
            && vb[0].abs() < 0.0001
            && vb[1].abs() < 0.0001
            && (vb[2] - size.width()).abs() < 0.01
            && (vb[3] - size.height()).abs() < 0.01
            && ["width=\"", "height=\""]
                .iter()
                .all(|key| attr(key).is_some_and(|s| s.ends_with("mm")))
            && header.contains(if board { "PCBNEW" } else { "Eeschema-SVG" });
        let mut fit = Rect::NOTHING;
        if verified {
            let kinds = if board {
                ["geometry", "pads", "footprints"]
            } else {
                ["components", "pins", "components"]
            };
            for kind in kinds {
                for v in &p.rows[kind] {
                    if !board && v["sheet"] != sheet {
                        continue;
                    }
                    for key in ["position_nm", "start_nm", "end_nm"] {
                        if let Some(pos) = nm(&v[key]) {
                            fit.extend_with(pos)
                        }
                    }
                }
            }
        }
        if fit.is_negative() {
            fit = Rect::from_min_size(Pos2::ZERO, vec2(size.width(), size.height()))
        } else {
            fit = fit.expand(if board { 5. } else { 10. })
        }
        Ok(Self {
            tree,
            fit,
            verified,
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
struct View {
    size: Vec2,
    scale: f32,
    center: Pos2,
    dpi: f32,
}
impl View {
    fn screen(&self, rect: Rect, p: Pos2) -> Pos2 {
        rect.center() + (p - self.center) * self.scale
    }
    fn raster(&self, draw: &Drawing, buf: &mut Option<tiny_skia::Pixmap>) -> Result<ColorImage> {
        let ratio = self.dpi.min(2800. / self.size.max_elem()).min(2.);
        let w = (self.size.x * ratio).round().max(1.) as u32;
        let h = (self.size.y * ratio).round().max(1.) as u32;
        if buf
            .as_ref()
            .is_none_or(|p| p.width() != w || p.height() != h)
        {
            *buf = tiny_skia::Pixmap::new(w, h)
        }
        let pix = buf.as_mut().context("Cannot allocate viewport")?;
        pix.fill(tiny_skia::Color::WHITE);
        let s = self.scale * ratio;
        let t = tiny_skia::Transform::from_row(
            s,
            0.,
            0.,
            s,
            w as f32 * 0.5 - self.center.x * s,
            h as f32 * 0.5 - self.center.y * s,
        );
        resvg::render(&draw.tree, t, &mut pix.as_mut());
        Ok(ColorImage::from_rgba_premultiplied(
            [w as usize, h as usize],
            pix.data(),
        ))
    }
}
type Render = (u64, Arc<Drawing>, View);
type Output = (u64, View, Result<ColorImage>);
pub struct Canvas {
    pub drawing: Option<Arc<Drawing>>,
    pub mark: Option<Pos2>,
    pub fit: bool,
    texture: Option<(TextureHandle, View)>,
    view: View,
    serial: u64,
    sent: Option<View>,
    sender: SyncSender<Render>,
    result: Receiver<Output>,
}
impl Canvas {
    pub fn new(ctx: Context) -> Self {
        let (sender, rx) = mpsc::sync_channel::<Render>(1);
        let (tx, result) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut buf = None;
            while let Ok(mut job) = rx.recv() {
                while let Ok(next) = rx.recv_timeout(Duration::from_millis(28)) {
                    job = next
                }
                let (id, draw, v) = job;
                let im = v.raster(&draw, &mut buf);
                if tx.send((id, v, im)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self {
            drawing: None,
            mark: None,
            fit: true,
            texture: None,
            view: View {
                size: Vec2::ZERO,
                scale: 1.,
                center: Pos2::ZERO,
                dpi: 1.,
            },
            serial: 0,
            sent: None,
            sender,
            result,
        }
    }
    pub fn reset(&mut self, drawing: Option<Arc<Drawing>>) {
        self.serial += 1;
        self.drawing = drawing;
        self.texture = None;
        self.sent = None;
        self.fit = true;
    }
    pub fn ready(&self) -> bool {
        self.texture.is_some()
    }
    pub fn zoom(&mut self, by: f32) {
        self.view.scale = (self.view.scale * by).clamp(0.05, 1500.)
    }
    pub fn nudge(&mut self) {
        self.view.center.x += 1. / self.view.scale
    }
    pub fn show(&mut self, ui: &mut Ui) -> Option<Pos2> {
        let (rect, r) = ui.allocate_exact_size(
            ui.available_size().max(Vec2::splat(1.)),
            Sense::click_and_drag(),
        );
        while let Ok((id, view, im)) = self.result.try_recv() {
            if id != self.serial {
                continue;
            }
            if let Ok(im) = im {
                let mut t = self.texture.take().map(|(t, _)| t);
                if let Some(t) = &mut t {
                    t.set(im, TextureOptions::LINEAR)
                } else {
                    t = Some(
                        ui.ctx()
                            .load_texture("KiCad viewport", im, TextureOptions::LINEAR),
                    )
                }
                self.texture = Some((t.unwrap(), view));
            }
        }
        let draw = self.drawing.clone()?;
        if r.clicked() || r.drag_started() {
            r.request_focus()
        }
        if r.has_focus() && ui.input(|i| i.key_pressed(Key::F)) {
            self.fit = true
        }
        self.view.size = rect.size();
        self.view.dpi = ui.ctx().pixels_per_point();
        if self.fit {
            self.view.center = draw.fit.center();
            self.view.scale = (rect.size() / draw.fit.size().max(Vec2::splat(1.)))
                .min_elem()
                .clamp(0.05, 1500.)
                * 0.92;
            self.fit = false;
        }
        if r.dragged() {
            self.view.center -= r.drag_delta() / self.view.scale
        }
        if r.hovered() {
            let (d, pos) = ui.input(|i| (i.smooth_scroll_delta.y, i.pointer.hover_pos()));
            if d.abs() > 0.01
                && let Some(cursor) = pos
            {
                let offset = cursor - rect.center();
                let world = self.view.center + offset / self.view.scale;
                self.zoom((d * 0.005).exp());
                self.view.center = world - offset / self.view.scale;
            }
        }
        let v = self.view;
        if self.sent != Some(v) {
            if self.sender.try_send((self.serial, draw.clone(), v)).is_ok() {
                self.sent = Some(v)
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(30))
            }
        }
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0., Color32::WHITE);
        if let Some((texture, old)) = &self.texture {
            let target = Rect::from_center_size(
                v.screen(rect, old.center),
                old.size * (v.scale / old.scale),
            );
            painter.image(
                texture.id(),
                target,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
            if draw.verified
                && let Some(point) = self.mark
            {
                let center = v.screen(rect, point);
                painter.circle(
                    center,
                    13.,
                    Color32::from_rgba_unmultiplied(14, 112, 255, 40),
                    Stroke::new(2_f32, Color32::from_rgb(12, 92, 223)),
                );
                painter.circle_stroke(
                    center,
                    16.,
                    Stroke::new(1_f32, Color32::from_rgb(12, 92, 223)),
                );
            }
        } else {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "Rendering preview…",
                FontId::proportional(15.),
                Color32::DARK_GRAY,
            );
        }
        if draw.verified
            && r.clicked()
            && let Some(pos) = r.interact_pointer_pos()
        {
            return Some(v.center + (pos - rect.center()) / v.scale);
        }
        None
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offset_at_zoom() {
        let v = View {
            size: vec2(800., 500.),
            scale: 8.,
            center: pos2(50., 45.),
            dpi: 2.,
        };
        let r = Rect::from_min_size(pos2(100., 85.), v.size);
        assert_eq!(v.screen(r, pos2(52., 50.)), pos2(516., 375.));
    }
}
