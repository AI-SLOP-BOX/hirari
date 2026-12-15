//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use crate::ameui::*;

impl HirariAmeApp {
    /// Live drag readout for the grabbed automation point, in the tempo
    /// readout's `X @ Y` shape (`TEMPO {bpm} BPM @ {beat} BEATS` in
    /// `draw_tempo`): the value being dragged to at the beat being
    /// dragged to. Produced from gesture state on every pointer Moved
    /// (canvas_impl), so no poll-snapshot round trip is needed; the
    /// same text describes the point the release commit writes.
    pub(in crate::ameui) fn auto_edit_readout(edit: &AutoEdit) -> String {
        let (min_value, max_value) = match edit.lane {
            0 => (0.0_f32, 2.0_f32),
            1 => (-1.0_f32, 1.0_f32),
            _ => (0.0_f32, 1.0_f32),
        };
        // An added point commits at its press beat (the commit below
        // ignores `delta_beats` for `None`); a grabbed point rides both
        // deltas, clamped exactly as the commit clamps it.
        let beat = match edit.point_index {
            Some(_) => (edit.orig_beat + edit.delta_beats).max(0.0),
            None => edit.orig_beat.max(0.0),
        };
        // Both commit arms clamp `orig + delta_value` (for a grabbed
        // point `orig_value` is its stored value, the same base the
        // commit adds `delta_value` to).
        let value = (edit.orig_value + edit.delta_value).clamp(min_value, max_value);
        format!("AUTO {value:.2} @ {beat:.2} BEATS")
    }

    /// Commits the automation gesture: one undo transaction around
    /// `set_automation_data` with beat-sorted native triples, mirroring
    /// the automation commit (it commits live during the drag
    /// inside the gesture's transaction; we commit once on release).
    pub(in crate::ameui) fn commit_auto_edit(&mut self) {
        let Some(edit) = self.auto_edit.take() else {
            return;
        };
        // Locked arrange refuses, like the fades/gain/move/trim/slip
        // committers: the commit is the authority even if a drag armed
        // earlier (the press guard in canvas_impl is silent, so this
        // refusal is silent too). The gesture is still consumed and the
        // point selection cleared, like a completed commit.
        if self.arrange_locked.get() {
            self.auto_point.set(None);
            self.auto_points.set(Vec::new());
            return;
        }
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
                // Group drag: every other selected point rides the same
                // beat/value delta from its own originals (curve field
                // untouched, so the pack below preserves each shape).
                for (other_index, other_beat, other_value) in &edit.others {
                    if let Some(other) = points.get_mut(*other_index) {
                        other.beat = (other_beat + edit.delta_beats).max(0.0);
                        other.value = (other_value + edit.delta_value).clamp(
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
                }
            }
            None => {
                points.push(crate::ui_shared::arrange_model::AutomationPoint {
                    curve: hirari_core_bridge::project_contracts::Curve::default(),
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
        let native = crate::ui_shared::arrange_model::pack_automation_points(&points, |beat| {
            core.beats_to_samples(beat) as f64
        });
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
        self.auto_points.set(Vec::new());
    }
}

#[cfg(test)]
mod locked_commit_tests {
    use super::*;

    fn fixture() -> (HirariAmeApp, std::rc::Rc<HirariCore>, u32) {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut native = Vec::new();
        for (beat, value) in [(0.0, 0.75), (2.0, 1.0), (4.0, 1.25)] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, 0.0]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.refresh_arrange_state(&core);
        (app, core, track)
    }

    fn volume_points(
        core: &std::rc::Rc<HirariCore>,
        track: u32,
    ) -> Vec<crate::ui_shared::arrange_model::AutomationPoint> {
        HirariAmeApp::read_arrange_tracks(core)
            .iter()
            .find(|item| item.id == track)
            .expect("seeded track must mirror")
            .volume_automation
            .clone()
    }

    fn arm_drag(app: &mut HirariAmeApp, track: u32) {
        app.auto_edit = Some(AutoEdit {
            track_id: track,
            lane: 0,
            point_index: Some(1),
            down_x: 0.0,
            down_y: 0.0,
            orig_beat: 2.0,
            orig_value: 1.0,
            delta_beats: 1.0,
            delta_value: 0.25,
            others: Vec::new(),
        });
        app.auto_point.set(Some(1));
        app.auto_points.set(vec![2]);
    }

    #[test]
    fn locked_auto_commit_refuses_then_unlocked_applies() {
        let (mut app, core, track) = fixture();
        let before = volume_points(&core, track);
        assert_eq!(before.len(), 3);

        app.arrange_locked.set(true);
        arm_drag(&mut app, track);
        app.commit_auto_edit();
        assert!(
            app.auto_edit.is_none(),
            "a refused commit must still consume the gesture"
        );
        assert_eq!(app.auto_point.get(), None);
        assert!(app.auto_points.get().is_empty());
        assert_eq!(
            volume_points(&core, track),
            before,
            "a locked auto commit must not touch the lane"
        );

        app.arrange_locked.set(false);
        arm_drag(&mut app, track);
        app.commit_auto_edit();
        let after = volume_points(&core, track);
        assert_eq!(after.len(), 3);
        let moved = after
            .iter()
            .find(|point| (point.beat - 3.0).abs() < 0.01)
            .expect("the grabbed point must land at beat 3");
        assert!(
            (moved.value - 1.25).abs() < 0.001,
            "unlocked commit must apply the drag: {moved:?}"
        );
        assert_eq!(app.auto_point.get(), None);
        assert!(app.auto_points.get().is_empty());
    }
}
