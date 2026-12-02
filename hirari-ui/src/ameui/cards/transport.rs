//! View cards for the AmeUI shell.
use crate::ameui::*;
impl HirariAmeApp {
    pub(crate) fn transport_view(&self, surface_width: u32) -> (View, View) {
        let content_width = surface_width.saturating_sub(20);
        // Drive density from the width actually assigned to this card. The
        // viewport can still be wide while the workspace and output strips
        // leave a narrow transport column.
        let compact = content_width < 622;
        let show_sample_rate = if compact {
            content_width >= 487
        } else {
            true
        };
        let button_size = if compact { 31 } else { 38 };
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
        let show_seconds = self.transport_time_seconds.get();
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
        let tempo_slider = SliderView::new(tempo, 20.0, 300.0)
            .action_id("transport.tempo")
            .on_change(move |value| {
                if let Some(core) = &tempo_core {
                    core.set_tempo(value);
                }
                tempo_state.set(value);
            });

        let loop_core = self.core.clone();
        let loop_state = self.loop_enabled.clone();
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
                    if let Some(core) = &loop_core {
                        core.set_loop(!loop_on);
                    }
                    loop_state.set(!loop_on);
                });
            if loop_on {
                button.primary()
            } else {
                button.secondary()
            }
        };
        let metro_core = self.core.clone();
        let metro_state = self.metronome_enabled.clone();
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
                    if let Some(core) = &metro_core {
                        core.set_metronome_enabled(!metro_on);
                    }
                    metro_state.set(!metro_on);
                });
            if metro_on {
                button.primary()
            } else {
                button.secondary()
            }
        };
        let settings_page = self.workspace_screen.clone();
        let settings_button = ButtonView::new("Audio settings")
            .content(icons::centered_button_icon("settings", 36, 40))
            .small()
            .secondary()
            .tooltip("Open audio and device settings")
            .action_id("transport.audio_settings")
            .on_press(move |_| settings_page.set("PROJECT".to_owned()));

        let button_spacing = if compact { 3 } else { 5 };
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
            children: if show_seconds {
                vec![
                    View::Text(seconds_position).font_size(23),
                    View::Caption("MIN · SEC".to_owned()).font_size(9),
                ]
            } else {
                vec![
                    View::Text(musical_position).font_size(23),
                    View::Caption("BAR · BEAT · TICK".to_owned()).font_size(9),
                ]
            },
        }
        .frame(Some(if compact { 84 } else { 114 }), Some(48));
        // Clicking the readout flips the display between bars and seconds,
        // the way every console DAW swaps its primary time readout.
        let time_mode_state = self.transport_time_seconds.clone();
        let position = ButtonView::new("TIME DISPLAY")
            .content(position_stack)
            .ghost()
            .tooltip("Toggle bars/seconds time display")
            .action_id("transport.time_mode")
            .on_press(move |_| time_mode_state.set(!time_mode_state.get()))
            .into();
        let tempo_value = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 0,
            children: vec![
                View::Text(format!("{tempo:.1}")).font_size(18),
                View::Caption("BPM".to_owned()).font_size(9),
            ],
        }
        .frame(Some(if compact { 48 } else { 64 }), Some(48));
        let tempo_control = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 0,
            children: vec![
                View::Caption("TEMPO".to_owned()).font_size(9),
                View::from(tempo_slider).frame(Some(if compact { 42 } else { 58 }), Some(28)),
            ],
        }
        .frame(Some(if compact { 42 } else { 58 }), Some(48));
        let signature = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 0,
            children: vec![
                View::Text(time_signature).font_size(16),
                View::Caption("SIG".to_owned()).font_size(9),
            ],
        }
        // "12/8" at 16px does not fit 36px.
        .frame(Some(if compact { 34 } else { 44 }), Some(48));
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
        .frame(Some(if compact { 34 } else { 48 }), Some(48));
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
        let mut transport_children = vec![
            buttons,
            View::Spacer.frame(Some(6), None),
            position,
            View::Spacer.frame(Some(6), None),
            tempo_control,
            tempo_value,
            View::Spacer.frame(Some(6), None),
            signature,
            View::Spacer.frame(Some(6), None),
            key,
        ];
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
                View::from(settings_button).frame(Some(36), Some(40)),
            ],
        }
        .frame(Some(70), Some(44));
        (transport, transport_accessories)
    }
}
