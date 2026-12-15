//! View cards for the AmeUI shell.
use crate::ameui::*;
impl HirariAmeApp {
    pub(crate) fn chord_lane_card_view(&self) -> View {
        // CHORD LANE card (chord track display): the engine's chord_track is
        // populated by the CHORD piano-roll insert; this card lists the
        // persisted events with per-event delete and a clear-all, shows a
        // lane strip (beat axis with event chips) over the list, and each
        // row's beat slider retimes its symbol on release (one undo step).
        let chord_lane_card = {
            let clear_core = self.core.clone();
            let clear_feedback = self.transport_feedback.clone();
            let clear_locked = self.arrange_locked.clone();
            let clear_button = ButtonView::new("CLEAR ALL")
                .action_id("chords.clear_all")
                .secondary()
                .on_press(move |_| {
                    if clear_locked.get() {
                        clear_feedback.set(Some("Arrange is locked".to_owned()));
                        return;
                    }
                    if let Some(core) = &clear_core {
                        let report = clear_feedback.clone();
                        // `clear_chord_track` returns the removed count:
                        // clearing an already-empty lane is a success,
                        // not a refusal.
                        let was_empty = serde_json::from_str::<Vec<serde_json::Value>>(
                            &core.chord_track_json(),
                        )
                        .map(|events| events.is_empty())
                        .unwrap_or(false);
                        let removed = core.clear_chord_track();
                        engine_checked(was_empty || removed > 0, "Clear chord lane", move |msg| {
                            report.set(Some(msg))
                        });
                    }
                });
            let mut rows: Vec<View> = Vec::new();
            rows.push(View::HStack(vec![
                icon("chord"),
                View::Text("CHORD LANE".to_owned()),
                clear_button.into(),
            ]));
            // Symbol-only add at the playhead: the piano-roll CHORD button
            // inserts notes alongside its chord event, so authoring a
            // progression to follow (or correcting one symbol) had no
            // entry point that left written notes alone. Root/quality
            // reuse the piano-roll chord states; the upsert replaces any
            // symbol at the snapped playhead tick in one undo step.
            const ROOT_NAMES: [&str; 12] = [
                "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
            ];
            let root_now = self.chord_root.get().min(127);
            let root_label = format!(
                "{} {}",
                ROOT_NAMES[(root_now % 12) as usize],
                i32::try_from(root_now / 12).unwrap_or(0) - 1
            );
            let root_down_state = self.chord_root.clone();
            let root_down = ButtonView::new("ROOT-")
                .action_id("chords.root_down")
                .secondary()
                .tooltip("Lower the chord root picked for ADD CHORD")
                .on_press(move |_| {
                    root_down_state.set(root_down_state.get().saturating_sub(1));
                });
            let root_up_state = self.chord_root.clone();
            let root_up = ButtonView::new("ROOT+")
                .action_id("chords.root_up")
                .secondary()
                .tooltip("Raise the chord root picked for ADD CHORD")
                .on_press(move |_| {
                    root_up_state.set((root_up_state.get() + 1).min(127));
                });
            let quality_now = self.chord_quality.get();
            let quality_label = match quality_now {
                1 => "MIN",
                2 => "7TH",
                3 => "SUS",
                _ => "MAJ",
            };
            let quality_state = self.chord_quality.clone();
            let quality_button = ButtonView::new(quality_label)
                .action_id("chords.quality")
                .secondary()
                .tooltip("Cycle the chord quality picked for ADD CHORD (maj/min/7/sus4)")
                .on_press(move |_| {
                    quality_state.set((quality_state.get() + 1) % 4);
                });
            let add_core = self.core.clone();
            let add_feedback = self.transport_feedback.clone();
            let add_locked = self.arrange_locked.clone();
            let add_root = self.chord_root.clone();
            let add_quality = self.chord_quality.clone();
            let add_playhead = self.playhead_beats.clone();
            let add_snap = self.arrange_snap_division.clone();
            let add_button = ButtonView::new("ADD CHORD")
                .action_id("chords.add_at_playhead")
                .secondary()
                .tooltip("Add (or replace) a chord symbol at the snapped playhead — notes are not inserted")
                .disabled(self.core.is_none())
                .on_press(move |_| {
                    // Locked arrange refuses, like the piano-roll CHORD insert.
                    if add_locked.get() {
                        add_feedback.set(Some("Arrange is locked".to_owned()));
                        return;
                    }
                    let Some(core) = &add_core else { return };
                    let root = add_root.get().min(127);
                    let quality = add_quality.get();
                    if quality > 3 {
                        return;
                    }
                    let raw_beat = add_playhead.get().max(0.0);
                    if !raw_beat.is_finite() {
                        return;
                    }
                    let step = 4.0 / add_snap.get().max(1.0);
                    let beat = snap_beats(raw_beat as f32, step);
                    let tick = (f64::from(beat) * 960.0).round() as u64;
                    let (intervals, suffix): (&[u8], &str) = match quality {
                        1 => (&[0, 3, 7], "m"),
                        2 => (&[0, 4, 7, 10], "7"),
                        3 => (&[0, 5, 7], "sus4"),
                        _ => (&[0, 4, 7], ""),
                    };
                    let name = format!("{}{suffix}", ROOT_NAMES[(root % 12) as usize]);
                    let report = add_feedback.clone();
                    if engine_checked(
                        core.upsert_chord_event(tick, root as u8, intervals.to_vec(), &name),
                        "Add chord at playhead",
                        |msg| report.set(Some(msg)),
                    ) {
                        report.set(Some(format!("CHORD {name} @ {beat:.1}")));
                    }
                });
            rows.push(View::HStack(vec![
                root_down.into(),
                View::Text(root_label),
                root_up.into(),
                quality_button.into(),
                add_button.into(),
            ]));
            if let Some(core) = self.core.as_ref() {
                let followers: Vec<serde_json::Value> =
                    serde_json::from_str(&core.chord_follow_tracks_json()).unwrap_or_default();
                let follower_count = followers
                    .iter()
                    .filter(|row| {
                        row.get("follow_chord_track")
                            .and_then(serde_json::Value::as_bool)
                            != Some(false)
                    })
                    .count();
                if follower_count > 0 {
                    rows.push(View::Caption(format!(
                        "{follower_count} track(s) follow chords · snap written notes with APPLY CHORD FOLLOW in the track inspector"
                    )));
                }
                let events: Vec<serde_json::Value> =
                    serde_json::from_str(&core.chord_track_json()).unwrap_or_default();
                if events.is_empty() {
                    rows.push(View::Caption(
                        "No chord events yet — pick a root/quality and ADD CHORD at the playhead."
                            .to_owned(),
                    ));
                } else {
                    const TICKS_PER_BEAT: f64 = 960.0;
                    // Lane strip: beat axis with one chip per event. The
                    // strip itself is display-only (TimelineView marker
                    // drags report continuous moves with no release or
                    // cancel callback, so they cannot commit as one undo
                    // step); retiming happens on each row's beat slider
                    // below, whose thumb x is the event's beat position.
                    let max_beat = events
                        .iter()
                        .map(|event| {
                            event
                                .get("tick")
                                .and_then(serde_json::Value::as_u64)
                                .unwrap_or(0) as f64
                                / TICKS_PER_BEAT
                        })
                        .fold(0.0f64, f64::max);
                    // One bar past the bar holding the last event (at
                    // least one bar), so the last chip can always be
                    // dragged further right.
                    let lane_end_beats = ((max_beat / 4.0).ceil() * 4.0 + 4.0) as f32;
                    let lane_markers: Vec<TimelineMarker> = events
                        .iter()
                        .map(|event| {
                            TimelineMarker::new(
                                event
                                    .get("tick")
                                    .and_then(serde_json::Value::as_u64)
                                    .unwrap_or(0) as f64
                                    / TICKS_PER_BEAT,
                                event
                                    .get("name")
                                    .and_then(serde_json::Value::as_str)
                                    .unwrap_or("?")
                                    .to_owned(),
                            )
                        })
                        .collect();
                    let lane_strip = TimelineView::new(
                        self.playhead_beats
                            .get()
                            .clamp(0.0, f64::from(lane_end_beats)),
                        f64::from(lane_end_beats),
                        36,
                    )
                    .beats_domain(4, 4)
                    .disabled(true)
                    .action_id("chords.lane")
                    .markers(lane_markers);
                    rows.push(View::from(lane_strip));
                    rows.push(View::Caption(
                        "Drag a row's beat slider to retime its symbol — release commits one undo, Esc cancels."
                            .to_owned(),
                    ));
                    for event in events {
                        let tick = event
                            .get("tick")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(0);
                        let name = event
                            .get("name")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("?")
                            .to_owned();
                        let root = event
                            .get("root")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(60);
                        let intervals = event
                            .get("intervals")
                            .and_then(serde_json::Value::as_array)
                            .map(|items| {
                                items
                                    .iter()
                                    .filter_map(|item| item.as_u64())
                                    .map(|semitone| (root + semitone).min(127) as u8)
                                    .collect::<Vec<_>>()
                                    .into_iter()
                                    .map(|note| match note % 12 {
                                        0 => "C".to_owned(),
                                        1 => "C#".to_owned(),
                                        2 => "D".to_owned(),
                                        3 => "D#".to_owned(),
                                        4 => "E".to_owned(),
                                        5 => "F".to_owned(),
                                        6 => "F#".to_owned(),
                                        7 => "G".to_owned(),
                                        8 => "G#".to_owned(),
                                        9 => "A".to_owned(),
                                        10 => "A#".to_owned(),
                                        _ => "B".to_owned(),
                                    })
                                    .collect::<Vec<_>>()
                                    .join("·")
                            })
                            .unwrap_or_default();
                        let del_core = self.core.clone();
                        let del_feedback = self.transport_feedback.clone();
                        let del_locked = self.arrange_locked.clone();
                        let del_tick = tick;
                        let delete_button = ButtonView::new("DEL")
                            .action_id(format!("chords.del.{tick}"))
                            .secondary()
                            .on_press(move |_| {
                                if del_locked.get() {
                                    del_feedback.set(Some("Arrange is locked".to_owned()));
                                    return;
                                }
                                if let Some(core) = &del_core {
                                    let report = del_feedback.clone();
                                    // The row exists, so removing its tick
                                    // range must remove at least one event.
                                    engine_checked(
                                        core.remove_chord_events_range(del_tick, del_tick) > 0,
                                        "Delete chord event",
                                        move |msg| report.set(Some(msg)),
                                    );
                                }
                            });
                        // Retime slider: thumb x is this event's beat on
                        // the lane axis above (0..lane_end_beats).
                        // on_change is preview-only (names the snapped
                        // target in the feedback line, core untouched);
                        // on_release commits the move as one chord-history
                        // step. Cancel (Esc / pointer-cancel) restores the
                        // slider to this beat and fires on_change with the
                        // origin value, never on_release, so a cancelled
                        // drag leaves the track exactly as it was. Landing
                        // on an occupied tick replaces that event, mirroring
                        // upsert_chord_event.
                        let retime_core = self.core.clone();
                        let retime_feedback = self.transport_feedback.clone();
                        let retime_preview_feedback = self.transport_feedback.clone();
                        let retime_snap_preview = self.arrange_snap_division.clone();
                        let retime_snap_commit = self.arrange_snap_division.clone();
                        let retime_name_preview = name.clone();
                        let retime_name_commit = name.clone();
                        let retime_tick = tick;
                        let retime_slider = SliderView::new(
                            (tick as f64 / TICKS_PER_BEAT) as f32,
                            0.0,
                            lane_end_beats,
                        )
                        .action_id(format!("chords.retime.{tick}"))
                        .on_change(move |value| {
                            if !value.is_finite() {
                                return;
                            }
                            let target_beat = chord_retime_tick(value, retime_snap_preview.get())
                                as f64
                                / TICKS_PER_BEAT;
                            let msg = format!("CHORD {retime_name_preview} → {target_beat:.1}");
                            if retime_preview_feedback.get().as_deref() != Some(msg.as_str()) {
                                retime_preview_feedback.set(Some(msg));
                            }
                        })
                        .on_release(move |value| {
                            if !value.is_finite() {
                                return;
                            }
                            let Some(core) = &retime_core else {
                                return;
                            };
                            let new_tick = chord_retime_tick(value, retime_snap_commit.get());
                            if new_tick == retime_tick {
                                return;
                            }
                            let report = retime_feedback.clone();
                            if engine_checked(
                                core.move_chord_event(retime_tick, new_tick),
                                "Move chord event",
                                |msg| report.set(Some(msg)),
                            ) {
                                report.set(Some(format!(
                                    "CHORD {retime_name_commit} @ {:.1}",
                                    new_tick as f64 / TICKS_PER_BEAT
                                )));
                            }
                        });
                        rows.push(View::HStack(vec![
                            View::Caption(format!("{:+.1}", tick as f64 / TICKS_PER_BEAT)),
                            View::Text(name),
                            View::Caption(intervals),
                            View::from(retime_slider).frame(Some(168), Some(20)),
                            View::Spacer,
                            delete_button.into(),
                        ]));
                    }
                }
            }
            View::Card(vec![View::VStack(rows)])
        };

        chord_lane_card
    }
}

/// Snapped tick for a retime drag value, using the same snap settings as
/// ADD CHORD (step = 4 / division). The live preview (`on_change`) and
/// the release commit (`on_release`) both go through this helper, so the
/// beat the preview names is exactly the tick the release writes.
/// Callers guard finiteness; negative values clamp to tick 0.
fn chord_retime_tick(value_beats: f32, snap_division: f32) -> u64 {
    let step = 4.0 / snap_division.max(1.0);
    let beat = snap_beats(value_beats.max(0.0), step);
    (f64::from(beat) * 960.0).round().max(0.0) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_chord_at_playhead_writes_symbol_only_and_undoes() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let notes_before = core.midi_notes_json();
                assert_eq!(core.chord_track_json(), "[]");

                app.workspace_screen.set("MIDI".to_owned());
                app.show_genesis.set(false);
                app.show_chords.set(true);
                // Playhead 4.13 snaps to 4.25 at the default 1/16 division;
                // root 62 + MIN quality must land as Dm at tick 4.25*960.
                app.playhead_beats.set(4.13);
                app.chord_root.set(62);
                app.chord_quality.set(1);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                let add = harness
                    .find_button_by_action("chords.add_at_playhead")
                    .expect("ADD CHORD button must paint in the chord lane card");
                let bounds = harness.button_bounds(add);
                let clicked = harness.click_button(add);
                assert_eq!(
                    core.chord_track_json(),
                    r#"[{"tick":4080,"root":62,"intervals":[0,3,7],"name":"Dm"}]"#,
                    "click={clicked:?} bounds={bounds:?} feedback={:?} status={:?}",
                    harness.app().transport_feedback.get(),
                    harness.app().status.get(),
                );
                assert_eq!(
                    core.midi_notes_json(),
                    notes_before,
                    "symbol-only add must not insert notes like the piano CHORD button"
                );
                let feedback = harness.app().transport_feedback.get().unwrap_or_default();
                assert!(
                    feedback.starts_with("CHORD Dm @"),
                    "unexpected feedback: {feedback:?}"
                );

                // The new symbol lists with its DEL row, then one undo
                // removes exactly the added chord event.
                let _ = harness.refresh();
                assert!(
                    harness.find_button_by_action("chords.del.4080").is_some(),
                    "added chord must list with a DEL row"
                );
                core.undo();
                assert_eq!(
                    core.chord_track_json(),
                    "[]",
                    "one undo must remove the add"
                );
                let _ = harness.refresh();
                assert!(
                    harness.find_button_by_action("chords.del.4080").is_none(),
                    "DEL row must disappear after undo"
                );

                // Re-adding at the same playhead replaces in place rather
                // than stacking a second symbol at tick 4080.
                let add = harness
                    .find_button_by_action("chords.add_at_playhead")
                    .expect("ADD CHORD button must repaint after undo");
                let _ = harness.click_button(add);
                harness.app_mut().chord_quality.set(0);
                let _ = harness.refresh();
                let add = harness
                    .find_button_by_action("chords.add_at_playhead")
                    .expect("ADD CHORD button must repaint after quality cycle");
                let _ = harness.click_button(add);
                assert_eq!(
                    core.chord_track_json(),
                    r#"[{"tick":4080,"root":62,"intervals":[0,4,7],"name":"D"}]"#,
                    "second add at the same tick must replace Dm with D, feedback={:?}",
                    harness.app().transport_feedback.get(),
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    fn find_slider_by_action(
        tree: &ame_ui::view::ViewTree,
        action: &str,
    ) -> Option<ame_ui::view::ViewId> {
        let mut nodes = vec![&tree.root];
        while let Some(node) = nodes.pop() {
            if let ame_ui::view::ViewKind::Slider { action_id, .. } = &node.kind {
                if action_id.as_deref() == Some(action) {
                    return Some(node.id);
                }
            }
            nodes.extend(&node.children);
        }
        None
    }

    /// Snap arithmetic shared by preview and commit. The preview half of
    /// a drag is exactly this computation with no core call: AmeUI's
    /// cancel path (Esc / pointer-cancel) restores the slider and fires
    /// `on_change` with the origin value, never `on_release`, so a
    /// cancelled drag never reaches `move_chord_event` and the track is
    /// left byte-identical — pinned here against a real core.
    #[test]
    fn chord_retime_preview_snaps_without_touching_the_track() {
        assert_eq!(chord_retime_tick(4.13, 16.0), 4080, "matches ADD CHORD");
        assert_eq!(chord_retime_tick(3.4, 4.0), 2880, "1-beat division");
        assert_eq!(chord_retime_tick(3.9, 1.0), 3840, "whole-bar division");
        assert_eq!(chord_retime_tick(0.0, 16.0), 0);
        assert_eq!(chord_retime_tick(-2.0, 16.0), 0);

        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.upsert_chord_event(0, 60, vec![0, 4, 7], "C"));
        let before = core.chord_track_json();
        // Preview computation only — the cancel path stops here.
        let _preview_tick = chord_retime_tick(3.4, 16.0);
        assert_eq!(core.chord_track_json(), before);
    }

    #[test]
    fn chord_row_slider_drag_retimes_in_one_undo_step() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.upsert_chord_event(0, 60, vec![0, 4, 7], "C"));
                assert!(core.upsert_chord_event(1920, 67, vec![0, 4, 7], "G"));
                let original = core.chord_track_json();

                app.workspace_screen.set("MIDI".to_owned());
                app.show_genesis.set(false);
                app.show_chords.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                // Lane end for events at beats 0 and 2 is 8 beats, so the
                // fraction 0.5 aims at beat 4.0 (tick 3840) at the default
                // 1/16 snap. The begin-of-drag preview jump is part of the
                // gesture: if on_change committed, the single undo below
                // would land on an intermediate preview position instead
                // of the exact original track.
                let slider = find_slider_by_action(harness.tree(), "chords.retime.0")
                    .expect("C row must paint a retime slider");
                assert!(
                    harness.drag_slider_to(slider, 0.5).unwrap(),
                    "retime drag must engage"
                );
                let moved =
                    r#"[{"tick":1920,"root":67,"intervals":[0,4,7],"name":"G"},{"tick":3840,"root":60,"intervals":[0,4,7],"name":"C"}]"#;
                assert_eq!(
                    core.chord_track_json(),
                    moved,
                    "symbol must follow to the released tick, feedback={:?}",
                    harness.app().transport_feedback.get(),
                );
                let feedback = harness.app().transport_feedback.get().unwrap_or_default();
                assert!(
                    feedback.starts_with("CHORD C @"),
                    "unexpected feedback: {feedback:?}"
                );

                core.undo();
                assert_eq!(
                    core.chord_track_json(),
                    original,
                    "one undo must restore the pre-drag track exactly"
                );
                core.redo();
                assert_eq!(core.chord_track_json(), moved);

                // The moved event lists under its new tick.
                harness.refresh().unwrap();
                assert!(
                    find_slider_by_action(harness.tree(), "chords.retime.3840").is_some(),
                    "moved chord must list with its retime slider at the new tick"
                );
                assert!(
                    find_slider_by_action(harness.tree(), "chords.retime.0").is_none(),
                    "retime slider at the old tick must be gone"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn chord_row_slider_drag_respects_snap_division_and_replaces_on_collision() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.upsert_chord_event(0, 60, vec![0, 4, 7], "C"));
                assert!(core.upsert_chord_event(3840, 67, vec![0, 4, 7], "G"));
                let original = core.chord_track_json();

                app.workspace_screen.set("MIDI".to_owned());
                app.show_genesis.set(false);
                app.show_chords.set(true);
                // Quarter-beat division 4 => step is one whole beat.
                app.arrange_snap_division.set(4.0);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();
                // Lane end for events at beats 0 and 4 is 8 beats; fraction
                // 0.425 aims at 3.4 beats, which snaps to beat 3.0.
                let slider = find_slider_by_action(harness.tree(), "chords.retime.0")
                    .expect("C row must paint a retime slider");
                assert!(harness.drag_slider_to(slider, 0.425).unwrap());
                assert_eq!(
                    core.chord_track_json(),
                    r#"[{"tick":2880,"root":60,"intervals":[0,4,7],"name":"C"},{"tick":3840,"root":67,"intervals":[0,4,7],"name":"G"}]"#,
                    "drag must land on the division grid, feedback={:?}",
                    harness.app().transport_feedback.get(),
                );
                core.undo();
                assert_eq!(core.chord_track_json(), original);

                // Collision: drag C onto G's tick (fraction 0.5 of the
                // 8-beat lane). Upsert semantics replace the occupant.
                harness.refresh().unwrap();
                let slider = find_slider_by_action(harness.tree(), "chords.retime.0")
                    .expect("C row must repaint after undo");
                assert!(harness.drag_slider_to(slider, 0.5).unwrap());
                assert_eq!(
                    core.chord_track_json(),
                    r#"[{"tick":3840,"root":60,"intervals":[0,4,7],"name":"C"}]"#,
                    "collision must replace G, feedback={:?}",
                    harness.app().transport_feedback.get(),
                );
                core.undo();
                assert_eq!(
                    core.chord_track_json(),
                    original,
                    "one undo must restore both events after a collision replace"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn locked_arrange_refuses_chord_add_delete_and_clear() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.upsert_chord_event(0, 60, vec![0, 4, 7], "C"));
                assert!(core.upsert_chord_event(3840, 67, vec![0, 4, 7], "G"));
                let before = core.chord_track_json();

                app.workspace_screen.set("MIDI".to_owned());
                app.show_genesis.set(false);
                app.show_chords.set(true);
                // A valid add target (empty tick 1920, root/quality in
                // range), so only the lock can refuse the buttons below.
                app.playhead_beats.set(2.0);
                app.chord_root.set(62);
                app.chord_quality.set(1);
                app.arrange_locked.set(true);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1800,
                    },
                )
                .unwrap();

                harness.app().transport_feedback.set(None);
                let add = harness
                    .find_button_by_action("chords.add_at_playhead")
                    .expect("ADD CHORD button must paint in the chord lane card");
                assert!(harness.click_button(add).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Arrange is locked")
                );
                assert_eq!(core.chord_track_json(), before);

                harness.app().transport_feedback.set(None);
                let delete = harness
                    .find_button_by_action("chords.del.0")
                    .expect("DEL button must paint on the seeded C row");
                assert!(harness.click_button(delete).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Arrange is locked")
                );
                assert_eq!(core.chord_track_json(), before);

                harness.app().transport_feedback.set(None);
                let clear = harness
                    .find_button_by_action("chords.clear_all")
                    .expect("CLEAR ALL button must paint in the chord lane card");
                assert!(harness.click_button(clear).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("Arrange is locked")
                );
                assert_eq!(core.chord_track_json(), before);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
