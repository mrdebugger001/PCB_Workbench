//! Interactive, indexed board geometry. The separate KiCad plot is authoritative.
use super::*;
use canvas::nm;
use std::collections::BTreeSet;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Measure,
    Track,
    Via,
    Text,
    Line,
    Box,
    Origin,
}
use Tool::*;
pub const TOOLS: [(Tool, &str, &str); 8] = [
    (Select, "Select", "Inspect a board object"),
    (Measure, "Ruler", "Measure between two points • M"),
    (Track, "Track", "Click connected straight segments • X"),
    (Via, "Via", "Place through via • V"),
    (Text, "Text", "Place a label"),
    (Line, "Line", "Draw a line"),
    (Box, "Rect", "Draw a rectangle"),
    (Origin, "Zero", "Set local ruler origin"),
];
pub const OBJECTS: [&str; 7] = [
    "Footprints",
    "Pads",
    "Tracks",
    "Vias",
    "Drawings",
    "Outlines",
    "Text",
];
pub struct LayoutView {
    pub native: bool,
    pub props: bool,
    pub panel: usize,
    pub tool: Tool,
    pub center: Pos2,
    pub zoom: f32,
    pub fit: bool,
    pub fit_net: bool,
    pub crosshair: bool,
    pub show_ref: bool,
    pub show_net: bool,
    pub cursor: Point,
    pub origin: Point,
    pub grid: f32,
    pub dots: bool,
    pub snap: bool,
    pub mil: bool,
    pub contrast: bool,
    pub opacity: f32,
    pub hidden: BTreeSet<String>,
    pub visible: [bool; 7],
    pub selectable: [bool; 7],
    pub filter: String,
    pub net: String,
    pub trace: Option<Value>,
    pub anchor: Option<Point>,
    pub ruler: Option<(Point, Point)>,
    pub additions: Vec<Addition>,
    pub redo: Vec<Addition>,
    pub width: f64,
    pub dia: f64,
    pub drill: f64,
    pub text: String,
    pub saved: Option<(Pos2, f32)>,
    pub tracks: usize,
    pub vias: usize,
}
impl Default for LayoutView {
    fn default() -> Self {
        Self {
            native: false,
            props: false,
            panel: 0,
            tool: Select,
            center: Pos2::ZERO,
            zoom: 1.,
            fit: true,
            fit_net: false,
            crosshair: false,
            show_ref: true,
            show_net: false,
            cursor: [0; 2],
            origin: [0; 2],
            grid: 0.5,
            dots: true,
            snap: true,
            mil: false,
            contrast: false,
            opacity: 0.9,
            hidden: Default::default(),
            visible: [true; 7],
            selectable: [true; 7],
            filter: String::new(),
            net: String::new(),
            trace: None,
            anchor: None,
            ruler: None,
            additions: vec![],
            redo: vec![],
            width: 0.25,
            dia: 0.65,
            drill: 0.3,
            text: "REV A".into(),
            saved: None,
            tracks: 0,
            vias: 0,
        }
    }
}
pub fn color(layer: &str) -> Color32 {
    let (r, g, b) = match layer {
        "F.Cu" => (253, 96, 95),
        "B.Cu" => (86, 151, 253),
        "In1.Cu" => (80, 219, 154),
        "In2.Cu" => (254, 171, 72),
        "In3.Cu" => (81, 219, 222),
        "In4.Cu" => (232, 117, 193),
        "In5.Cu" => (181, 150, 245),
        "F.CrtYd" | "B.CrtYd" => (162, 88, 177),
        "F.Fab" | "B.Fab" => (108, 145, 168),
        "Edge.Cuts" => (245, 224, 140),
        "F.SilkS" => (244, 245, 223),
        "B.SilkS" => (169, 192, 206),
        l if l.ends_with(".Cu") => (179, 219, 107),
        l if l.ends_with("Mask") => (131, 109, 192),
        _ => (121, 163, 189),
    };
    Color32::from_rgb(r, g, b)
}
fn pos([x, y]: Point) -> Pos2 {
    pos2(x as f32 / 1e6, y as f32 / 1e6)
}
pub fn distance(a: Point, b: Point) -> f64 {
    ((a[0] - b[0]) as f64).hypot((a[1] - b[1]) as f64) / 1e6
}
fn arc_points(start: Pos2, mid: Pos2, end: Pos2) -> Vec<Pos2> {
    let u = mid - start;
    let v = end - start;
    let det = 2. * (u.x * v.y - u.y * v.x);
    if det.abs() < 0.001 {
        return vec![start, mid, end];
    }
    let center = start
        + vec2(
            v.y * u.length_sq() - u.y * v.length_sq(),
            u.x * v.length_sq() - v.x * u.length_sq(),
        ) / det;
    let a = (start - center).angle();
    let b = (end - center).angle();
    let sweep = if det > 0. {
        (b - a).rem_euclid(std::f32::consts::TAU)
    } else {
        -(a - b).rem_euclid(std::f32::consts::TAU)
    };
    let radius = start.distance(center);
    let steps = (radius.sqrt() * sweep.abs()).clamp(5., 96.) as usize;
    (0..=steps)
        .map(|i| center + Vec2::angled(a + sweep * i as f32 / steps as f32) * radius)
        .collect()
}
fn line_distance(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let d = b - a;
    p.distance(a + d * ((p - a).dot(d) / d.length_sq().max(1e-8)).clamp(0., 1.))
}
fn span(v: &Value, key: &str) -> f32 {
    v[key].as_f64().unwrap_or_default() as f32 / 1e6
}
fn category(k: &str, v: &Value) -> usize {
    match k {
        "footprints" => 0,
        "pads" => 1,
        "geometry" => match strval(v, "type") {
            "segment" => 2,
            "via" => 3,
            _ => 4,
        },
        "zones" => 5,
        "artwork" => 4,
        _ => 6,
    }
}
impl LayoutView {
    pub fn set_net(&mut self, p: &Project, name: &str) {
        self.net = name.to_owned();
        self.trace = p
            .trace_net(
                name,
                &Page {
                    limit: Some(1),
                    ..Default::default()
                },
            )
            .ok();
        self.anchor = None;
    }
    pub fn undo(&mut self, redo: bool) {
        self.anchor = None;
        let (src, dst) = if redo {
            (&mut self.redo, &mut self.additions)
        } else {
            (&mut self.additions, &mut self.redo)
        };
        if let Some(change) = src.pop() {
            dst.push(change)
        }
    }
    pub fn units(&self, mm: f64) -> String {
        if self.mil {
            format!("{:.2} mil", mm / 0.0254)
        } else {
            format!("{mm:.4} mm")
        }
    }
    pub fn change_tool(&mut self, tool: Tool) {
        self.tool = tool;
        self.anchor = None;
    }
    pub fn click(&mut self, p: &Project, layer: &str, a: Point) -> anyhow::Result<()> {
        let width_nm = (self.width * 1e6).round() as i64;
        let layer = layer.into();
        let net = self.net.clone();
        let change = match self.tool {
            Select => return Ok(()),
            Origin => {
                self.origin = a;
                self.change_tool(Select);
                return Ok(());
            }
            Via => Addition::Via {
                at_nm: a,
                size_nm: (self.dia * 1e6).round() as i64,
                drill_nm: (self.drill * 1e6).round() as i64,
                net,
            },
            Text => Addition::Text {
                at_nm: a,
                layer,
                text: self.text.clone(),
            },
            t => {
                if t == Track {
                    anyhow::ensure!(
                        !self.net.is_empty(),
                        "Choose a net in Appearance or start on a pad"
                    )
                }
                let Some(start_nm) = self.anchor else {
                    self.anchor = Some(a);
                    return Ok(());
                };
                let end_nm = a;
                match t {
                    Track => Addition::Segment {
                        start_nm,
                        end_nm,
                        width_nm,
                        layer,
                        net,
                    },
                    Line => Addition::Line {
                        start_nm,
                        end_nm,
                        width_nm,
                        layer,
                    },
                    Box => Addition::Rectangle {
                        start_nm,
                        end_nm,
                        width_nm,
                        layer,
                    },
                    _ => {
                        self.ruler = Some((start_nm, end_nm));
                        self.anchor = None;
                        return Ok(());
                    }
                }
            }
        };
        anyhow::ensure!(
            self.additions.len() < 500,
            "Maximum 500 additions per candidate"
        );
        change.validate(p)?;
        self.additions.push(change);
        self.redo.clear();
        self.anchor = (self.tool == Track).then_some(a);
        Ok(())
    }
    fn fit_view(&mut self, p: &Project, r: Rect) {
        let mut bounds = Rect::NOTHING;
        for k in ["geometry", "pads", "footprints", "zones", "texts"] {
            for v in &p.rows[k] {
                if self.fit_net && !self.net.is_empty() && v["board_net"] != self.net {
                    continue;
                }
                if let Some(a) = position(v) {
                    bounds.extend_with(a)
                }
                if let Some(b) = nm(&v["end_nm"]) {
                    bounds.extend_with(b)
                }
                if let Some(pts) = v["points_nm"].as_array() {
                    for a in pts.iter().filter_map(nm) {
                        bounds.extend_with(a)
                    }
                }
            }
        }
        if bounds.is_negative() {
            bounds = Rect::from_min_size(Pos2::ZERO, vec2(100., 80.))
        }
        self.center = bounds.center();
        self.zoom = ((r.size() - Vec2::splat(54.)).max(Vec2::splat(1.))
            / bounds.size().max(Vec2::splat(5.)))
        .min_elem()
        .clamp(0.01, 1500.);
        self.fit = false;
        self.fit_net = false;
    }
    fn display_layer<'a>(
        &self,
        v: &'a Value,
        active: &'a str,
        obj: usize,
        copper: &[&'a str],
    ) -> Option<&'a str> {
        let on = |l: &str| !self.hidden.contains(l);
        let layer = strval(v, "layer");
        if let Some(a) = v["layers"].as_array().filter(|a| !a.is_empty()) {
            if a.iter().any(|l| l == "*.Cu")
                || (obj == 3 && a.iter().any(|l| l == "F.Cu") && a.iter().any(|l| l == "B.Cu"))
            {
                return if active.ends_with(".Cu") && on(active) {
                    Some(active)
                } else {
                    copper.iter().copied().find(|l| on(l))
                };
            }
            let mut list = a
                .iter()
                .filter_map(Value::as_str)
                .filter(|l| on(l) && (obj != 1 || l.ends_with(".Cu")));
            if list.clone().any(|l| l == active) {
                return Some(active);
            }
            return list.next();
        }
        on(layer).then_some(layer)
    }
}
const ACCENT: Color32 = Color32::from_rgb(75, 231, 245);
const BG: Color32 = Color32::from_rgb(7, 21, 37);
const GOLD: Color32 = Color32::from_rgb(255, 219, 109);
impl App {
    pub fn is_layout(&self) -> bool {
        self.board && self.layout.native
    }
    pub fn open_layout(&mut self) {
        if !self.p.as_ref().is_some_and(|p| p.pcb.is_some()) {
            return;
        }
        self.board = true;
        self.layout.native = true;
        self.next_preview = false;
        self.canvas.reset(None);
        self.status =
            "Layout • indexed geometry and outlines. Use KiCad plot for artwork and fills.".into();
    }
    pub fn tool(&mut self, t: Tool) {
        self.open_layout();
        self.layout.change_tool(t);
        if matches!(t, Line | Box | Text) && self.layer.ends_with(".Cu") {
            self.layer = "F.SilkS".into()
        }
        if matches!(t, Track | Via) {
            if !self.layer.ends_with(".Cu") {
                self.layer = "F.Cu".into()
            }
            if self.layout.net.is_empty() {
                self.right = true;
                self.layout.panel = 2;
            }
        }
        self.layout.hidden.remove(&self.layer);
    }
    pub fn layout_canvas(&mut self, ui: &mut Ui, p: &Project) {
        let (r, response) = ui.allocate_exact_size(
            ui.available_size().max(Vec2::splat(1.)),
            Sense::click_and_drag(),
        );
        let pen = ui.painter_at(r);
        pen.rect_filled(r, 0., BG);
        let s = &mut self.layout;
        if s.fit {
            s.fit_view(p, r)
        }
        let pointer = response.hover_pos().unwrap_or(r.center());
        if response.dragged() {
            s.center -= response.drag_delta() / s.zoom;
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            let before = s.zoom;
            s.zoom = (before * (scroll * 0.005).exp()).clamp(0.01, 1500.);
            s.center += (pointer - r.center()) * (1. / before - 1. / s.zoom);
        }
        if response.secondary_clicked() {
            s.change_tool(Select)
        }
        let (center, z) = (s.center, s.zoom);
        let screen = |p: Pos2| r.center() + (p - center) * z;
        let world = |p: Pos2| center + (p - r.center()) / z;
        let local = world(pointer);
        let step = if s.snap { s.grid as f64 * 1e6 } else { 1. };
        let quant = |v: f32| ((v as f64 * 1e6 / step).round() * step).round() as i64;
        if response.hovered() {
            s.cursor = [quant(local.x), quant(local.y)]
        }
        if s.dots {
            let mut space = s.grid * z;
            while space < 14. {
                space *= 2.
            }
            let zero = screen(Pos2::ZERO);
            let mut x = r.left() + (zero.x - r.left()).rem_euclid(space);
            while x < r.right() {
                let mut y = r.top() + (zero.y - r.top()).rem_euclid(space);
                while y < r.bottom() {
                    pen.rect_filled(
                        Rect::from_center_size(pos2(x, y), Vec2::splat(1.25)),
                        0.,
                        Color32::from_rgb(54, 78, 102),
                    );
                    y += space;
                }
                x += space;
            }
        }
        let copper = p.copper_layers();
        let mut nearest = None;
        let mut best = 9.;
        let mut snap = None;
        let mut delta = 9.;
        let mut data = Vec::new();
        for k in [
            "zones",
            "artwork",
            "geometry",
            "pads",
            "footprints",
            "texts",
        ] {
            for v in &p.rows[k] {
                let obj = category(k, v);
                if !s.visible[obj] {
                    continue;
                }
                let Some(l) = s.display_layer(v, &self.layer, obj, &copper) else {
                    continue;
                };
                let Some(a) = position(v) else { continue };
                let a = screen(a);
                let b = nm(&v["end_nm"]).map(screen).unwrap_or(a);
                let w = (span(v, "width_nm") * z).max(1.);
                let size = nm(&v["size_nm"])
                    .map(|q| q.to_vec2() * z)
                    .unwrap_or_default();
                if obj != 5
                    && k != "artwork"
                    && !r.intersects(Rect::from_two_pos(a, b).expand(size.max_elem().max(w) + 80.))
                {
                    continue;
                }
                let lit = !s.net.is_empty() && v["board_net"] == s.net;
                let rank = if lit {
                    4
                } else if obj == 5 {
                    0
                } else if l == self.layer {
                    2
                } else {
                    1
                };
                let rank = if obj == 0 || obj == 6 {
                    5
                } else if obj == 1 || obj == 3 {
                    3
                } else {
                    rank
                };
                data.push((rank, k, v, obj, l, a, b, w, size, lit));
            }
        }
        data.sort_by_key(|row| row.0);
        for (_, kind, v, obj, l, a, b, w, size, lit) in data {
            let mut c = if lit {
                GOLD
            } else if obj == 1 && v["drill_nm"].is_number() {
                Color32::from_rgb(219, 167, 105)
            } else if obj == 3 {
                Color32::from_rgb(153, 198, 217)
            } else if v["keepout"] == true {
                Color32::from_rgb(255, 131, 66)
            } else {
                color(l)
            };
            let fade = if !s.net.is_empty() && !lit && l != "Edge.Cuts" {
                0.22
            } else if s.contrast && l != self.layer && l != "Edge.Cuts" {
                0.2
            } else {
                s.opacity
            };
            c = c.gamma_multiply(if lit { 1. } else { fade });
            let mut d = a.distance(pointer);
            match obj {
                0 => {
                    if s.show_ref
                        && (z
                            > (if p.rows["footprints"].len() > 100 {
                                8.
                            } else {
                                3.5
                            })
                            || d < 24.)
                    {
                        pen.circle_stroke(a, 2., Stroke::new(1.0_f32, c));
                        pen.text(
                            a - vec2(
                                0.,
                                if strval(v, "reference").starts_with("TP") {
                                    z * 0.85 + 3.
                                } else {
                                    4.
                                },
                            ),
                            Align2::CENTER_BOTTOM,
                            strval(v, "reference"),
                            FontId::monospace((z * 0.72).clamp(9., 14.)),
                            Color32::from_white_alpha(if s.net.is_empty() { 205 } else { 80 }),
                        );
                    }
                }
                1 | 3 => {
                    let size = if obj == 3 {
                        Vec2::splat(w)
                    } else {
                        size.max(Vec2::splat(1.))
                    };
                    let angle = -(v["angle_deg"].as_f64().unwrap_or(0.) as f32).to_radians();
                    let rotation = emath::Rot2::from_angle(angle);
                    let rel = rotation.inverse() * (pointer - a);
                    d = (rel.abs() - size * 0.5).max(Vec2::ZERO).length();
                    if obj == 3 || v["shape"] == "circle" {
                        pen.circle_filled(a, size.x / 2., c);
                    } else if v["shape"] == "oval" {
                        let t = size.min_elem();
                        let shift = rotation * ((size - Vec2::splat(t)) * 0.5);
                        pen.line_segment([a - shift, a + shift], Stroke::new(t, c));
                        for q in [a - shift, a + shift] {
                            pen.circle_filled(q, t * 0.5, c);
                        }
                    } else {
                        let corners = Rect::from_center_size(Pos2::ZERO, size);
                        let points = [
                            corners.left_top(),
                            corners.right_top(),
                            corners.right_bottom(),
                            corners.left_bottom(),
                        ]
                        .map(|p| a + rotation * p.to_vec2());
                        pen.add(Shape::convex_polygon(points.to_vec(), c, Stroke::NONE));
                    }
                    let hole = span(v, "drill_nm") * z / 2.;
                    if hole > 0.3 {
                        pen.circle_filled(a, hole, BG);
                    }
                    if size.min_elem() > 15. && obj == 1 {
                        pen.text(
                            a,
                            Align2::CENTER_CENTER,
                            strval(v, "pin"),
                            FontId::monospace(11.),
                            if hole > 3. { Color32::WHITE } else { BG },
                        );
                    }
                }
                4 if kind == "artwork" => {
                    let mut pts: Vec<_> = v["points_nm"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(nm)
                        .map(screen)
                        .collect();
                    if v["type"] == "fp_circle" {
                        let radius = pts[0].distance(pts[1]);
                        pen.circle_stroke(a, radius, Stroke::new(w, c));
                        d = (d - radius).abs();
                    } else {
                        if v["type"] == "fp_arc" {
                            pts = arc_points(pts[0], pts[1], pts[2])
                        }
                        d = f32::INFINITY;
                        for pair in pts.windows(2) {
                            d = d.min(line_distance(pointer, pair[0], pair[1]))
                        }
                        pen.line(pts, Stroke::new(w, c));
                    }
                }
                5 => {
                    let mut pts: Vec<_> = v["points_nm"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(nm)
                        .map(screen)
                        .collect();
                    if let Some(first) = pts.first() {
                        pts.push(*first)
                    }
                    d = f32::INFINITY;
                    for pair in pts.windows(2) {
                        d = d.min(line_distance(pointer, pair[0], pair[1]))
                    }
                    if v["keepout"] == true && pts.len() == 5 {
                        let rect = Rect::from_points(&pts);
                        let corners = pts.iter().all(|q| {
                            (q.x == rect.min.x || q.x == rect.max.x)
                                && (q.y == rect.min.y || q.y == rect.max.y)
                        });
                        if corners && r.intersects(rect) {
                            let clip = pen.with_clip_rect(rect.intersect(r));
                            let area = clip.clip_rect();
                            let mut x = area.left() - area.height();
                            while x < area.right() {
                                clip.line_segment(
                                    [pos2(x, area.bottom()), pos2(x + area.height(), area.top())],
                                    Stroke::new(1.0_f32, c.gamma_multiply(0.58)),
                                );
                                x += 7.;
                            }
                            pen.text(
                                rect.center(),
                                Align2::CENTER_CENTER,
                                "KEEP OUT",
                                FontId::monospace(12.),
                                GOLD,
                            );
                        }
                    }
                    pen.line(pts, Stroke::new(if lit { 2.5 } else { 1.35_f32 }, c));
                }
                6 => {
                    if z > 4. {
                        pen.text(
                            a,
                            Align2::CENTER_CENTER,
                            strval(v, "value"),
                            FontId::monospace((z * 0.8).clamp(8., 24.)),
                            c,
                        );
                    }
                }
                _ => {
                    if v["type"] == "gr_rect" {
                        let rect = Rect::from_two_pos(a, b);
                        pen.rect_stroke(rect, 0., Stroke::new(w, c), StrokeKind::Middle);
                        d = rect.signed_distance_to_pos(pointer).abs();
                    } else {
                        pen.line_segment([a, b], Stroke::new(w, c));
                        d = (line_distance(pointer, a, b) - w * 0.5).max(0.);
                    }
                }
            }
            if s.show_net && obj == 2 && a.distance(b) > 85. && z > 11. {
                pen.text(
                    a.lerp(b, 0.5),
                    Align2::CENTER_CENTER,
                    strval(v, "board_net"),
                    FontId::monospace(11.),
                    Color32::WHITE,
                );
            }
            if s.selectable[obj] && d <= best {
                best = d;
                nearest = Some(v)
            }
            if s.snap && matches!(obj, 1..=3) {
                for (loc, key) in [
                    (a, if obj == 1 { "position_nm" } else { "start_nm" }),
                    (b, "end_nm"),
                ] {
                    if loc.distance(pointer) < delta
                        && let Ok(pt) = serde_json::from_value::<Point>(v[key].clone())
                    {
                        delta = loc.distance(pointer);
                        snap = Some((pt, strval(v, "board_net")));
                    }
                }
            }
        }
        if let Some(v) = self.sel.as_ref().filter(|v| v["document"] == json!(p.pcb))
            && let Some(at) = position(v)
        {
            pen.circle_stroke(screen(at), 11., Stroke::new(2.0_f32, ACCENT));
        }
        if response.hovered()
            && let Some((pt, _)) = snap
        {
            s.cursor = pt
        }
        let map = |pt| screen(pos(pt));
        if !self.stale
            && self.problems.show
            && let Some(Addition::Segment {
                start_nm,
                end_nm,
                width_nm,
                layer,
                ..
            }) = &self.problems.overlay
            && !s.hidden.contains(layer)
        {
            let ends = [map(*start_nm), map(*end_nm)];
            let color = if self.problems.verified {
                Color32::from_rgb(69, 233, 167)
            } else {
                Color32::from_rgb(255, 176, 68)
            };
            let w = (*width_nm as f32 * z / 1e6).max(3.);
            pen.line_segment(ends, Stroke::new(w + 9., color.gamma_multiply(0.25)));
            pen.line_segment(ends, Stroke::new(w, color));
            for pt in ends {
                pen.circle_stroke(pt, 10., Stroke::new(2.0_f32, color));
            }
        }
        if !self.stale
            && let Some(item) = self.sel.as_ref().filter(|v| v["type"] == "expected_pad")
            && let Some(pt) = position(item)
        {
            let point = screen(pt);
            let warning = Color32::from_rgb(255, 172, 64);
            let size = (0.85 * z).max(13.);
            pen.circle_stroke(point, size, Stroke::new(2.0_f32, warning));
            for y in [-1., 1.] {
                let delta = vec2(7., y * 7.);
                pen.line_segment(
                    [point - delta, point + delta],
                    Stroke::new(2.0_f32, warning),
                );
            }
            pen.text(
                point + vec2(0., size + 6.),
                Align2::CENTER_TOP,
                format!(
                    "Expected {}.{}",
                    strval(item, "reference"),
                    strval(item, "pin")
                ),
                FontId::proportional(14.),
                warning,
            );
        }
        for addition in &s.additions {
            match addition {
                Addition::Segment {
                    start_nm: a,
                    end_nm: b,
                    width_nm,
                    ..
                }
                | Addition::Line {
                    start_nm: a,
                    end_nm: b,
                    width_nm,
                    ..
                } => {
                    pen.line_segment(
                        [map(*a), map(*b)],
                        Stroke::new((*width_nm as f32 * z / 1e6).max(1.5), ACCENT),
                    );
                }
                Addition::Rectangle {
                    start_nm: a,
                    end_nm: b,
                    ..
                } => {
                    pen.rect_stroke(
                        Rect::from_two_pos(map(*a), map(*b)),
                        0.,
                        Stroke::new(1.50_f32, ACCENT),
                        StrokeKind::Middle,
                    );
                }
                Addition::Via {
                    at_nm: a, size_nm, ..
                } => {
                    pen.circle_stroke(
                        map(*a),
                        (*size_nm as f32 * z / 2e6).max(2.),
                        Stroke::new(2.0_f32, ACCENT),
                    );
                }
                Addition::Text { at_nm: a, text, .. } => {
                    pen.text(
                        map(*a),
                        Align2::CENTER_CENTER,
                        text,
                        FontId::monospace(z.clamp(9., 28.)),
                        ACCENT,
                    );
                }
            }
        }
        let mouse = map(s.cursor);
        if response.hovered() && s.crosshair {
            let stroke = Stroke::new(1.0_f32, Color32::from_white_alpha(105));
            pen.vline(mouse.x, r.y_range(), stroke);
            pen.hline(r.x_range(), mouse.y, stroke);
        }
        if response.hovered() && s.tool != Select {
            response.clone().on_hover_cursor(CursorIcon::Crosshair);
            pen.circle_stroke(mouse, 5., Stroke::new(1.50_f32, ACCENT));
            if let Some(a) = s.anchor {
                let start = map(a);
                if s.tool == Box {
                    pen.rect_stroke(
                        Rect::from_two_pos(start, mouse),
                        0.,
                        Stroke::new(1.0_f32, ACCENT),
                        StrokeKind::Middle,
                    );
                } else {
                    pen.line_segment([start, mouse], Stroke::new(1.50_f32, ACCENT));
                }
                pen.text(
                    mouse + vec2(10., -9.),
                    Align2::LEFT_BOTTOM,
                    s.units(distance(a, s.cursor)),
                    FontId::monospace(13.),
                    ACCENT,
                );
            }
        }
        if let Some((a, b)) = s.ruler {
            pen.line_segment([map(a), map(b)], Stroke::new(1.80_f32, GOLD));
            for p in [a, b] {
                pen.circle_filled(map(p), 3., GOLD);
            }
            pen.text(
                map(a).lerp(map(b), 0.5) - vec2(0., 6.),
                Align2::CENTER_BOTTOM,
                s.units(distance(a, b)),
                FontId::monospace(14.),
                GOLD,
            );
        }
        let info = if s.tool != Select {
            TOOLS.iter().find(|t| t.0 == s.tool).unwrap().2
        } else {
            "Layout   /   Zone outlines only"
        };
        pen.text(
            r.left_top() + vec2(12., 10.),
            Align2::LEFT_TOP,
            info,
            FontId::proportional(13.),
            Color32::from_rgb(163, 191, 216),
        );
        if response.clicked() {
            if s.tool == Select {
                if response.double_clicked()
                    && let Some(net) = nearest
                        .map(|v| strval(v, "board_net"))
                        .filter(|n| !n.is_empty())
                {
                    s.set_net(p, net);
                    s.panel = 2;
                    self.right = true;
                }
                self.sel = nearest.cloned();
                if self.sel.is_some() {
                    s.props = true;
                    self.left = true;
                }
            } else if !self.stale {
                if matches!(s.tool, Track | Via)
                    && s.net.is_empty()
                    && let Some((_, net)) = snap
                {
                    s.set_net(p, net)
                }
                if let Err(e) = s.click(p, &self.layer, s.cursor) {
                    self.status = e.to_string();
                    self.error = true;
                    self.bottom = true
                } else {
                    self.error = false;
                    self.status = format!(
                        "{} staged additions • original unchanged",
                        s.additions.len()
                    );
                }
            }
        }
        if response.hovered()
            && s.tool == Select
            && let Some(v) = nearest
        {
            let name = ["reference", "pin", "type", "board_net", "layer"]
                .map(|key| strval(v, key))
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("   ");
            response.on_hover_text(name);
        }
    }
}
