//! View cards for the AmeUI shell.
use crate::ameui::*;

/// Formats wall-clock seconds as SMPTE-style `HH:MM:SS:FF` at `fps`
/// (non-finite seconds clamp to zero, invalid fps falls back to 30).
pub(in crate::ameui) fn format_smpte_position(seconds: f64, fps: u32) -> String {
    let seconds = if seconds.is_finite() && seconds > 0.0 {
        seconds
    } else {
        0.0
    };
    let fps = if fps == 0 { 30 } else { fps.min(240) };
    let total_seconds = seconds.floor() as u64;
    let frames = ((seconds - total_seconds as f64) * f64::from(fps))
        .floor()
        .clamp(0.0, f64::from(fps - 1)) as u64;
    let hours = total_seconds / 3600;
    let minutes = (total_seconds / 60) % 60;
    let secs = total_seconds % 60;
    format!("{hours:02}:{minutes:02}:{secs:02}:{frames:02}")
}

/// One punch locator point for status text, or an em dash when unset.
pub(in crate::ameui) fn punch_point_label(point: Option<u64>) -> String {
    point.map_or_else(|| "—".to_owned(), |sample| sample.to_string())
}
impl HirariAmeApp {
    pub(crate) fn transport_view(&self, surface_width: u32) -> (View, View) {
        let content_width = surface_width.saturating_sub(20);
        // Drive density from the width actually assigned to this card. The
        // viewport can still be wide while the workspace and output strips
        // leave a narrow transport column.
        let compact = content_width < 622;
        let tight = content_width < 360;
        let show_sample_rate = if compact { content_width >= 487 } else { true };
        let show_tempo_slider = !tight;
        let show_key = !tight;
        let button_size = if tight {
            27
        } else if compact {
            28
        } else {
            38
        };
        let playing = self.playing.get();
        let tempo = self.tempo.get();
        let beats = self.playhead_beats.get();
        let sample_rate = self.sample_rate.get();
        let measure_starts = self.measure_starts.get();
        let time_signatures = self
            .core
            .as_ref()
            .map(|core| valid_time_signatures(&core.get_time_signature_events()))
            .unwrap_or_default();
        let measure = measure_starts
            .iter()
            .rev()
            .find(|measure| f64::from(measure.beat) <= beats.max(0.0))
            .copied()
            .unwrap_or(MeasureStart {
                beat: 0.0,
                number: 1,
            });
        let (_, denominator) = time_signature_at(&time_signatures, beats.max(0.0) as f32);
        let beat_units_per_bar_beat = 4.0 / f64::from(denominator.max(1));
        let beat_position =
            ((beats.max(0.0) - f64::from(measure.beat)) / beat_units_per_bar_beat).max(0.0);
        let beat_number = beat_position.floor() as u32 + 1;
        let tick_digit = (beat_position.fract() * 10.0).round().clamp(0.0, 9.0) as u32;
        let musical_position = format!("{}.{}.{}", measure.number, beat_number, tick_digit);
        // The tempo map runs in the engine's beat->sample integration, so the
        // seconds readout is exact even under tempo ramps: playhead beat ->
        // sample -> wall time, never a per-section approximation.
        let seconds = if sample_rate > 0.0 {
            self.core
                .as_ref()
                .map(|core| core.beats_to_samples(beats.max(0.0)) as f64 / sample_rate)
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let seconds_position = format!("{}:{:04.1}", (seconds / 60.0).floor(), seconds % 60.0);
        let sample_position = self
            .core
            .as_ref()
            .map(|core| core.beats_to_samples(beats.max(0.0)))
            .unwrap_or(0);
        let time_mode = self.transport_time_mode.get();
        let (sync_fps, _) = super::audio_settings::sync_fps_value();
        let smpte_fps = u32::from(if sync_fps == 0 { 30 } else { sync_fps });
        let smpte_position = format_smpte_position(seconds, smpte_fps);
        let (numerator, denominator) = time_signature_at(&time_signatures, beats.max(0.0) as f32);
        let time_signature = format!("{numerator}/{denominator}");
        let recording = self.recording_active.get();
        let play_commands = self.transport_commands.clone();
        let play_button = ButtonView::new(if playing { "Pause" } else { "Play" })
            .content(icons::centered_button_icon(
                if playing { "pause" } else { "play" },
                button_size,
                40,
            ))
            .tooltip(if playing {
                "Pause playback"
            } else {
                "Start playback"
            })
            .action_id("transport.play")
            .primary()
            .on_press(move |_| {
                play_commands
                    .borrow_mut()
                    .push(TransportCommand::TogglePlay)
            });

        let stop_commands = self.transport_commands.clone();
        let stop_button = ButtonView::new("Stop")
            .content(icons::centered_button_icon("stop", button_size, 40))
            .tooltip("Stop playback or finish recording")
            .action_id("transport.stop")
            .secondary()
            .on_press(move |_| stop_commands.borrow_mut().push(TransportCommand::Stop));

        let rewind_core = self.core.clone();
        let rewind_button = ButtonView::new("Start")
            .content(icons::centered_button_icon("rewind", button_size, 40))
            .tooltip("Return to the start of the arrangement")
            .action_id("transport.rewind")
            .secondary()
            .disabled(recording)
            .on_press(move |_| {
                if let Some(core) = &rewind_core {
                    core.set_playhead(0);
                }
            });

        let record_commands = self.transport_commands.clone();
        let record_button = ButtonView::new(if recording {
            "Finish recording"
        } else {
            "Record"
        })
        .content(icons::centered_button_icon(
            if recording { "stop" } else { "record" },
            button_size,
            40,
        ))
        .tooltip(if recording {
            "Finish recording and place the take"
        } else {
            "Record audio to armed tracks from the playhead"
        })
        .action_id("transport.record")
        .disabled(self.recording_processing.get())
        .on_press(move |_| {
            record_commands
                .borrow_mut()
                .push(TransportCommand::ToggleRecord)
        });
        let record_button = if recording {
            record_button.destructive()
        } else {
            record_button.secondary()
        };

        let tempo_core = self.core.clone();
        let tempo_state = self.tempo.clone();
        let tempo_feedback = self.transport_feedback.clone();
        let tempo_slider = SliderView::new(tempo, 20.0, 300.0)
            .action_id("transport.tempo")
            .on_change(move |value| {
                if let Some(core) = &tempo_core {
                    let report = tempo_feedback.clone();
                    // Continuous drag: surface a refusal once, deduped
                    // like the fade sliders, and only move the local
                    // tempo mirror when the engine accepted the value.
                    if engine_checked(core.set_tempo(value), "Set tempo", move |msg| {
                        if report.get().as_deref() != Some(msg.as_str()) {
                            report.set(Some(msg));
                        }
                    }) {
                        tempo_state.set(value);
                    }
                }
            });

        let loop_core = self.core.clone();
        let loop_state = self.loop_enabled.clone();
        let loop_feedback = self.transport_feedback.clone();
        let loop_on = self.loop_enabled.get();
        let loop_button = {
            let button = ButtonView::new(if loop_on { "Loop On" } else { "Loop" })
                .content(icons::centered_button_icon("loop", button_size, 40))
                .tooltip(if loop_on {
                    "Disable loop"
                } else {
                    "Enable loop"
                })
                .action_id("transport.loop")
                .disabled(recording)
                .on_press(move |_| {
                    let target = !loop_on;
                    // `set_loop` is void (and refuses during a recording
                    // preview), so re-read the engine truth after the
                    // set and only move the local mirror on a match.
                    let accepted = loop_core.as_ref().is_some_and(|core| {
                        core.set_loop(target);
                        core.is_loop_enabled() == target
                    });
                    let report = loop_feedback.clone();
                    if engine_checked(accepted, "Toggle loop", move |msg| {
                        report.set(Some(msg));
                    }) {
                        loop_state.set(target);
                    }
                });
            if loop_on {
                button.primary()
            } else {
                button.secondary()
            }
        };
        let metro_core = self.core.clone();
        let metro_state = self.metronome_enabled.clone();
        let metro_feedback = self.transport_feedback.clone();
        let metro_on = self.metronome_enabled.get();
        let metro_button = {
            let button = ButtonView::new(if metro_on { "Click On" } else { "Click" })
                .content(icons::centered_button_icon("metronome", 30, 40))
                .tooltip(if metro_on {
                    "Disable metronome"
                } else {
                    "Enable metronome"
                })
                .action_id("transport.metronome")
                .on_press(move |_| {
                    let target = !metro_on;
                    // `set_metronome_enabled` is void, so re-read the
                    // engine truth after the set and only move the
                    // local mirror on a match.
                    let accepted = metro_core.as_ref().is_some_and(|core| {
                        core.set_metronome_enabled(target);
                        core.is_metronome_enabled() == target
                    });
                    let report = metro_feedback.clone();
                    if engine_checked(accepted, "Toggle metronome", move |msg| {
                        report.set(Some(msg));
                    }) {
                        metro_state.set(target);
                    }
                });
            if metro_on {
                button.primary()
            } else {
                button.secondary()
            }
        };
        // Independent punch locators, next to the Cycle/loop toggle: the
        // toggle arms punch recording on the punch points (never the
        // cycle range), and Set In/Set Out stamp the points at the
        // playhead. When punch is on and both points form a valid
        // range, the arrange canvas paints it as a display-only locator
        // in its ruler band; the feedback text names both points too.
        let punch_core = self.core.clone();
        let punch_feedback = self.transport_feedback.clone();
        let punch_on = self
            .core
            .as_ref()
            .is_some_and(|core| core.is_punch_enabled());
        let punch_disabled = self.core.is_none() || recording;
        let punch_button = {
            let toggle_core = punch_core.clone();
            let toggle_feedback = punch_feedback.clone();
            let button = ButtonView::new("Punch")
                .small()
                .tooltip(if punch_on {
                    "Disable punch recording (independent of cycle)"
                } else {
                    "Enable punch recording (independent of cycle)"
                })
                .action_id("transport.punch")
                .disabled(punch_disabled)
                .on_press(move |_| {
                    let Some(core) = &toggle_core else {
                        return;
                    };
                    let target = !core.is_punch_enabled();
                    let report = toggle_feedback.clone();
                    if core.set_punch_points(
                        core.punch_start_sample(),
                        core.punch_end_sample(),
                        target,
                    ) {
                        report.set(Some(format!(
                            "Punch {} · in {} · out {}",
                            if target { "on" } else { "off" },
                            punch_point_label(core.punch_start_sample()),
                            punch_point_label(core.punch_end_sample())
                        )));
                    } else {
                        report.set(Some(
                            "Punch could not be enabled: set punch in and out first".to_owned(),
                        ));
                    }
                });
            if punch_on {
                button.primary()
            } else {
                button.secondary()
            }
        };
        let punch_in_button = {
            let set_core = punch_core.clone();
            let set_feedback = punch_feedback.clone();
            ButtonView::new("Set In")
                .small()
                .tooltip("Set punch-in at the playhead")
                .action_id("transport.punch_in")
                .disabled(punch_disabled)
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &set_core else {
                        return;
                    };
                    let playhead = core.get_playhead();
                    // A punch-out at/before the new in-point would invert
                    // the pair; clear it (the setter refuses an inverted
                    // pair) and say so in the feedback.
                    let out = core.punch_end_sample().filter(|end| *end > playhead);
                    let cleared = out.is_none() && core.punch_end_sample().is_some();
                    let report = set_feedback.clone();
                    if core.set_punch_points(Some(playhead), out, core.is_punch_enabled()) {
                        let mut message = format!(
                            "Punch in {playhead} · out {}",
                            punch_point_label(core.punch_end_sample())
                        );
                        if cleared {
                            message.push_str(" · punch out cleared");
                        }
                        report.set(Some(message));
                    } else {
                        report.set(Some(
                            "Punch in not set: move the playhead before punch-out, or disable punch first"
                                .to_owned(),
                        ));
                    }
                })
        };
        let punch_out_button = {
            let set_core = punch_core.clone();
            let set_feedback = punch_feedback.clone();
            ButtonView::new("Set Out")
                .small()
                .tooltip("Set punch-out at the playhead")
                .action_id("transport.punch_out")
                .disabled(punch_disabled)
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &set_core else {
                        return;
                    };
                    let playhead = core.get_playhead();
                    // Mirror of Set In: an in-point at/after the new
                    // out-point would invert the pair, so clear it.
                    let start = core.punch_start_sample().filter(|start| *start < playhead);
                    let cleared = start.is_none() && core.punch_start_sample().is_some();
                    let report = set_feedback.clone();
                    if core.set_punch_points(start, Some(playhead), core.is_punch_enabled()) {
                        let mut message = format!(
                            "Punch out {playhead} · in {}",
                            punch_point_label(core.punch_start_sample())
                        );
                        if cleared {
                            message.push_str(" · punch in cleared");
                        }
                        report.set(Some(message));
                    } else {
                        report.set(Some(
                            "Punch out not set: move the playhead after punch-in, or disable punch first"
                                .to_owned(),
                        ));
                    }
                })
        };
        let settings_page = self.workspace_screen.clone();
        let settings_button = ButtonView::new("Audio settings")
            .content(icons::centered_button_icon("settings", 36, 40))
            .small()
            .secondary()
            .tooltip("Open audio and device settings")
            .action_id("transport.audio_settings")
            .on_press(move |_| settings_page.set("PROJECT".to_owned()));

        let button_spacing = if tight || compact { 2 } else { 5 };
        let buttons = View::Stack {
            axis: ame_ui::view::StackAxis::Horizontal,
            spacing: button_spacing,
            children: vec![
                View::from(rewind_button).frame(Some(button_size), Some(40)),
                View::from(play_button).frame(Some(button_size), Some(40)),
                View::from(stop_button).frame(Some(button_size), Some(40)),
                View::from(record_button).frame(Some(button_size), Some(40)),
                View::from(loop_button).frame(Some(button_size), Some(40)),
            ],
        }
        .frame(Some(button_size * 5 + button_spacing * 4), Some(44));
        // Readout frames must fit their longest realistic text: "999.9.9" at
        // 23px and "299.9" at 18px. The old 108/78px frames truncated both —
        // the tempo readout rendered as "12…" for 120 BPM — and the position
        // digits painted over the tempo control next door.
        let position_stack = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 0,
            children: match time_mode {
                1 => vec![
                    View::Text(seconds_position).font_size(23),
                    View::Caption("MIN · SEC".to_owned()).font_size(9),
                ],
                2 => vec![
                    View::Text(format!("{sample_position}")).font_size(if compact {
                        15
                    } else {
                        18
                    }),
                    View::Caption("SAMPLES".to_owned()).font_size(9),
                ],
                3 => vec![
                    View::Text(smpte_position).font_size(if compact { 13 } else { 16 }),
                    View::Caption(format!("SMPTE {smpte_fps} FPS")).font_size(9),
                ],
                _ => vec![
                    View::Text(musical_position).font_size(if tight { 21 } else { 23 }),
                    View::Caption(if tight {
                        "BAR·BEAT·TICK".to_owned()
                    } else {
                        "BAR · BEAT · TICK".to_owned()
                    })
                    .font_size(9),
                ],
            },
        }
        .frame(Some(if tight { 76 } else if compact { 80 } else { 114 }), Some(48));
        // Clicking the readout cycles bars/seconds/samples like a console
        // DAW's primary time display.
        let time_mode_state = self.transport_time_mode.clone();
        let position = ButtonView::new("TIME DISPLAY")
            .content(position_stack)
            .ghost()
            .tooltip("Cycle time display: bars / time / samples / SMPTE")
            .action_id("transport.time_mode")
            .on_press(move |_| time_mode_state.set((time_mode_state.get() + 1) % 4))
            .into();
        let tempo_value = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 0,
            children: vec![
                View::Text(format!("{tempo:.1}")).font_size(18),
                View::Caption("BPM".to_owned()).font_size(9),
            ],
        }
        .frame(Some(if tight { 42 } else if compact { 44 } else { 64 }), Some(48));
        let tempo_control = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 0,
            children: vec![
                View::Caption("TEMPO".to_owned()).font_size(9),
                View::from(tempo_slider)
                    .with_accessibility_name("Tempo")
                    .frame(Some(if tight { 42 } else if compact { 48 } else { 58 }), Some(32)),
            ],
        }
        .frame(Some(if tight { 42 } else if compact { 48 } else { 58 }), Some(48));
        let signature = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 0,
            children: vec![
                View::Text(time_signature).font_size(16),
                View::Caption("SIG".to_owned()).font_size(9),
            ],
        }
        // "12/8" at 16px does not fit 36px.
        .frame(Some(if tight { 30 } else if compact { 32 } else { 44 }), Some(48));
        let key_label = self.core.as_ref().map_or_else(
            || "—".to_owned(),
            |core| {
                let note_names = [
                    "C", "C♯", "D", "E♭", "E", "F", "F♯", "G", "A♭", "A", "B♭", "B",
                ];
                let root = note_names[core.tonal_root().rem_euclid(12) as usize];
                let suffix = [
                    "", "m", "hm", "mm", " Dor", " Phr", " Lyd", " Mix", " Aeo", " Loc", " Pent",
                ];
                format!(
                    "{root}{}",
                    suffix
                        .get(core.tonal_scale_type() as usize)
                        .copied()
                        .unwrap_or("")
                )
            },
        );
        // Compact key notation ("Am", not "A min"): the long form wrapped
        // into two lines inside the 48px slot and painted over the card edge.
        let key = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 0,
            children: vec![
                View::Text(key_label).font_size(if compact { 11 } else { 13 }),
                View::Caption("KEY".to_owned()).font_size(9),
            ],
        }
        .frame(Some(if tight { 30 } else if compact { 32 } else { 48 }), Some(48));
        // Before the engine reports a rate the label showed "0 Hz"; show a
        // placeholder instead of a false number.
        let sample_rate_label = if sample_rate > 0.0 {
            format!("{sample_rate:.0} Hz")
        } else {
            "— Hz".to_owned()
        };
        // The whole row must fit the transport surface's content area
        // (surface width minus 20px of horizontal padding, 660px at the
        // default viewport). Anything wider gets flex-compressed and every readout
        // truncates, so the frames here sum to at most that budget.
        // Explicit spacing 0: View::HStack carries a default 10px gap which
        // added 80px here and flex-compressed every readout into ellipses
        // ("120.0" → "12…"). The spacers below own all separation.
        let gap = if tight { 4 } else { 6 };
        let mut transport_children = vec![
            buttons,
            View::Spacer.frame(Some(gap), None),
            position,
            View::Spacer.frame(Some(gap), None),
        ];
        if show_tempo_slider {
            transport_children.push(tempo_control);
        }
        transport_children.push(tempo_value);
        transport_children.push(View::Spacer.frame(Some(gap), None));
        transport_children.push(signature);
        if show_key {
            transport_children.push(View::Spacer.frame(Some(gap), None));
            transport_children.push(key);
        }
        if show_sample_rate {
            transport_children.extend([
                View::Spacer.frame(Some(6), None),
                View::Caption(sample_rate_label)
                    .font_size(9)
                    .frame(Some(48), None),
            ]);
        }
        let transport = View::Stack {
            axis: ame_ui::view::StackAxis::Horizontal,
            spacing: 0,
            children: transport_children,
        };
        let transport_accessories = View::Stack {
            axis: ame_ui::view::StackAxis::Horizontal,
            spacing: 4,
            children: vec![
                View::from(metro_button).frame(Some(30), Some(40)),
                View::from(punch_button).frame(Some(54), Some(40)),
                View::from(punch_in_button).frame(Some(54), Some(40)),
                View::from(punch_out_button).frame(Some(60), Some(40)),
                View::from(settings_button).frame(Some(36), Some(40)),
            ],
        }
        .frame(Some(250), Some(44));
        (transport, transport_accessories)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn tempo_slider_and_toggles_only_move_local_state_on_engine_accept() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        // Probe precondition: the engine refuses non-finite tempo (the
        // slider range itself always yields finite in-range values, so
        // the refusal surface is exercised by the checked gate, while
        // this harness pass pins the accept path end to end).
        assert!(!core.set_tempo(f32::NAN));
        core.set_loop(false);
        core.set_metronome_enabled(false);
        app.loop_enabled.set(false);
        app.metronome_enabled.set(false);
        app.show_genesis.set(false);
        app.transport_feedback.set(None);

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        let slider = find_slider_by_action(harness.tree(), "transport.tempo")
            .expect("tempo slider must paint");
        // Fraction for 150 BPM in the 20..=300 slider range.
        assert!(harness.drag_slider_to(slider, 130.0 / 280.0).unwrap());
        let expected = core.get_tempo();
        assert!(
            (expected - 150.0).abs() < 3.0,
            "engine tempo must follow the drag, got {expected}"
        );
        assert_eq!(
            harness.app().tempo.get(),
            expected,
            "local tempo mirror must match the accepted engine value"
        );
        assert_eq!(harness.app().transport_feedback.get(), None);

        let loop_button = harness.find_button("Loop").expect("loop toggle must paint");
        assert!(harness.click_button(loop_button).unwrap());
        assert!(harness.app().loop_enabled.get());
        assert!(core.is_loop_enabled());
        assert_eq!(harness.app().transport_feedback.get(), None);

        harness.refresh().unwrap();
        let metro_button = harness
            .find_button("Click")
            .expect("metronome toggle must paint");
        assert!(harness.click_button(metro_button).unwrap());
        assert!(harness.app().metronome_enabled.get());
        assert!(core.is_metronome_enabled());
        assert_eq!(harness.app().transport_feedback.get(), None);
    }

    #[test]
    fn punch_buttons_stamp_points_at_playhead_and_toggle() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        app.show_genesis.set(false);
        // Fresh core: punch off, no points — the toggle must refuse until
        // both points exist.
        assert!(!core.is_punch_enabled());
        assert_eq!(core.punch_start_sample(), None);

        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1586,
                height: 992,
            },
        )
        .unwrap();

        let punch = harness
            .find_button("Punch")
            .expect("punch toggle must paint");
        assert!(harness.click_button(punch).unwrap());
        assert!(!core.is_punch_enabled());
        assert!(harness
            .app()
            .transport_feedback
            .get()
            .unwrap_or_default()
            .contains("set punch in and out first"));
        harness.refresh().unwrap();

        // Set Out first (at beat 8), then Set In (at beat 4): each stamps
        // the playhead sample and names both points in the feedback.
        let out_sample = core.beats_to_samples(8.0);
        core.set_playhead(out_sample);
        let set_out = harness
            .find_button("Set Out")
            .expect("set punch-out button must paint");
        assert!(harness.click_button(set_out).unwrap());
        assert_eq!(core.punch_end_sample(), Some(out_sample));
        assert!(harness
            .app()
            .transport_feedback
            .get()
            .unwrap_or_default()
            .contains(&format!("Punch out {out_sample}")));
        harness.refresh().unwrap();

        let in_sample = core.beats_to_samples(4.0);
        core.set_playhead(in_sample);
        let set_in = harness
            .find_button("Set In")
            .expect("set punch-in button must paint");
        assert!(harness.click_button(set_in).unwrap());
        assert_eq!(core.punch_start_sample(), Some(in_sample));
        assert_eq!(core.punch_end_sample(), Some(out_sample));
        harness.refresh().unwrap();

        let punch = harness
            .find_button("Punch")
            .expect("punch toggle must paint");
        assert!(harness.click_button(punch).unwrap());
        assert!(core.is_punch_enabled());
        assert!(harness
            .app()
            .transport_feedback
            .get()
            .unwrap_or_default()
            .contains("Punch on"));
        harness.refresh().unwrap();

        let punch = harness
            .find_button("Punch")
            .expect("punch toggle must paint");
        assert!(harness.click_button(punch).unwrap());
        assert!(!core.is_punch_enabled());
        assert_eq!(core.punch_start_sample(), Some(in_sample));
        assert_eq!(core.punch_end_sample(), Some(out_sample));
    }

    #[test]
    fn time_display_cycles_bars_time_and_samples() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.apply_audio_config(48_000, 512));
        app.show_genesis.set(false);
        app.sample_rate.set(48_000.0);
        app.playhead_beats.set(4.0);
        app.transport_time_mode.set(0);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 900,
            },
        )
        .unwrap();
        let texts = harness.texts();
        assert!(texts.iter().any(|text| text == "BAR · BEAT · TICK"));
        harness.app_mut().transport_time_mode.set(1);
        harness.refresh().unwrap();
        let texts = harness.texts();
        assert!(texts.iter().any(|text| text == "MIN · SEC"));
        harness.app_mut().transport_time_mode.set(2);
        harness.refresh().unwrap();
        let texts = harness.texts();
        assert!(texts.iter().any(|text| text == "SAMPLES"));
        let samples = core.beats_to_samples(4.0).to_string();
        assert!(
            texts.iter().any(|text| text == &samples),
            "samples display must show the playhead sample count {samples}: {texts:?}"
        );
        let time_display = harness
            .find_button_by_action("transport.time_mode")
            .expect("time display button must paint");
        let _ = harness.click_button(time_display);
        assert_eq!(harness.app().transport_time_mode.get(), 3);
        harness.refresh().unwrap();
        let texts = harness.texts();
        assert!(
            texts.iter().any(|text| text.starts_with("SMPTE ")),
            "SMPTE mode must paint its frame-rate caption: {texts:?}"
        );
        let smpte_expected = format_smpte_position(
            core.beats_to_samples(4.0) as f64 / 48_000.0,
            u32::from(super::super::audio_settings::sync_fps_value().0.max(1)),
        );
        assert!(
            texts.iter().any(|text| text == &smpte_expected),
            "SMPTE mode must paint the timecode {smpte_expected} at the playhead"
        );
        let time_display = harness
            .find_button_by_action("transport.time_mode")
            .expect("time display button must still paint");
        let _ = harness.click_button(time_display);
        assert_eq!(harness.app().transport_time_mode.get(), 0);
    }

    #[test]
    fn smpte_position_formats_frames_and_clamps_invalid_input() {
        assert_eq!(format_smpte_position(0.0, 30), "00:00:00:00");
        assert_eq!(format_smpte_position(2.0, 30), "00:00:02:00");
        assert_eq!(format_smpte_position(1.5, 30), "00:00:01:15");
        assert_eq!(format_smpte_position(3661.96, 25), "01:01:01:24");
        assert_eq!(format_smpte_position(f64::NAN, 30), "00:00:00:00");
        assert_eq!(format_smpte_position(-4.0, 0), "00:00:00:00");
    }
}
