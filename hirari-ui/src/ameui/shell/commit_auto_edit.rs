//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use crate::ameui::*;

impl HirariAmeApp {
    /// Commits the automation gesture: one undo transaction around
    /// `set_automation_data` with beat-sorted native triples, mirroring
    /// the automation commit (it commits live during the drag
    /// inside the gesture's transaction; we commit once on release).
    pub(in crate::ameui) fn commit_auto_edit(&mut self) {
        let Some(edit) = self.auto_edit.take() else {
            return;
        };
        let Some(core) = self.core.clone() else {
            return;
        };
        let tracks = self.tracks.get();
        let Some(track) = tracks.iter().find(|track| track.id == edit.track_id) else {
            return;
        };
        let mut plugin_lane: Option<(u32, u32)> = None;
        let mut points: Vec<crate::ui_shared::arrange_model::AutomationPoint> = match edit.lane {
            0 => track.volume_automation.clone(),
            1 => track.pan_automation.clone(),
            lane_index => {
                let Some(lane_data) = track.plugin_automation.get((lane_index - 2) as usize) else {
                    return;
                };
                plugin_lane = Some((lane_data.plugin_index, lane_data.parameter_id));
                lane_data.points.clone()
            }
        };
        match edit.point_index {
            Some(index) => {
                let Some(point) = points.get_mut(index) else {
                    return;
                };
                point.beat = (edit.orig_beat + edit.delta_beats).max(0.0);
                point.value = (point.value + edit.delta_value).clamp(
                    match edit.lane {
                        0 => 0.0,
                        1 => -1.0,
                        _ => 0.0,
                    },
                    match edit.lane {
                        0 => 2.0,
                        1 => 1.0,
                        _ => 1.0,
                    },
                );
            }
            None => {
                points.push(crate::ui_shared::arrange_model::AutomationPoint {
                    beat: edit.orig_beat.max(0.0),
                    value: (edit.orig_value + edit.delta_value).clamp(
                        match edit.lane {
                            0 => 0.0,
                            1 => -1.0,
                            _ => 0.0,
                        },
                        match edit.lane {
                            0 => 2.0,
                            1 => 1.0,
                            _ => 1.0,
                        },
                    ),
                });
            }
        }
        points.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        let native: Vec<f64> = points
            .iter()
            .flat_map(|point| {
                let time = core.beats_to_samples(f64::from(point.beat.max(0.0))) as f64;
                [time, f64::from(point.value), 0.0]
            })
            .collect();
        core.begin_undo_transaction("Edit Automation");
        let accepted = if let Some((plugin_index, parameter_id)) = plugin_lane {
            core.set_plugin_automation(edit.track_id, plugin_index, parameter_id, native)
        } else {
            core.set_automation_data(edit.track_id, edit.lane, native)
        };
        if engine_checked(accepted, "Automation edit", |msg| {
            self.set_transport_feedback(msg)
        }) {
            let _ended = end_undo_checked(&core, "Automation edit", |msg| {
                self.set_transport_feedback(msg)
            });
            self.refresh_arrange_state(&core);
        } else {
            abort_undo_checked(&core, "Automation edit", |msg| {
                let current = self.transport_feedback.get();
                self.transport_feedback.set(Some(match current {
                    Some(existing) => format!("{existing} · UNDO ABORT FAILED"),
                    None => msg,
                }));
            });
        }
        self.auto_point.set(None);
    }
}
