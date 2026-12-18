//! Source-bound diagnostic navigation and read-only candidate comparison.
use super::*;

#[derive(Default)]
pub struct Problems {
    pub groups: Vec<Problem>,
    pub overlay: Option<Addition>,
    pub show: bool,
    pub verified: bool,
    pub ignored: usize,
}

impl App {
    pub fn group_controls(&mut self, ui: &mut Ui) {
        let mut locate = None;
        let mut repair = None;
        let can_repair = !self.stale
            && self.busy.is_none()
            && !self.chat.busy()
            && self.layout.additions.is_empty();
        for problem in &self.problems.groups {
            ui.push_id((&problem.issue_keys, &problem.title), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(format!("Source  ·  {}  ·  {}  ·  {}", problem.family, problem.net, problem.title));
                    ui.weak(format!("{} linked", problem.issue_keys.len()));
                    for (label, id) in &problem.links {
                        if ui.add_enabled(!self.stale, Link::new(label)).on_hover_text(id).clicked() {
                            locate = Some((problem.net.clone(), id.clone()));
                        }
                    }
                    if self.problems.overlay.is_none() && problem.segment.is_some()
                        && ui.add_enabled(can_repair, Button::new("Repair on copy"))
                            .on_hover_text("Recheck the saved source and try one straight segment on a separate candidate")
                            .clicked() {
                        repair = Some(problem.net.clone());
                    }
                });
                ui.small(&problem.reason);
            });
        }
        if self.problems.ignored > 0 {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!(
                    "{} ignored checks · Strict clearance blocked",
                    self.problems.ignored
                ),
            );
        }
        if let Some((net, id)) = locate {
            self.locate_chat(&net, &id);
        }
        if let Some(net) = repair {
            self.start(Task::Repair(net));
        }
    }

    pub fn overlay_controls(&mut self, ui: &mut Ui) {
        if !self.is_layout() || self.stale {
            return;
        }
        let Some(Addition::Segment {
            start_nm,
            end_nm,
            layer,
            width_nm,
            net,
        }) = &self.problems.overlay
        else {
            return;
        };
        let length = layout::distance(*start_nm, *end_nm);
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.problems.show, false, "Source");
            ui.selectable_value(&mut self.problems.show, true, "Changes");
            ui.strong(format!("+ {length:.2} mm  ·  {layer}  ·  {net}"));
            ui.small(format!("{:.2} mm wide", *width_nm as f64 / 1e6));
            if self.problems.verified {
                ui.colored_label(Color32::from_rgb(62, 182, 146), "2 islands joined");
            } else {
                ui.colored_label(ui.visuals().warn_fg_color, "Unverified");
            }
        });
    }
}
