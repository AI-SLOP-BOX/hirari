//! View cards for the AmeUI shell.
use crate::ameui::*;
impl HirariAmeApp {
    pub(crate) fn transport_view(&self) -> (View, View) {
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
        let seconds_position = format!(
            "{}:{:04.1}",
            (seconds / 60.0).floor(),
            seconds % 60.0
        );
        let show_seconds = self.transport_time_seconds.get();
        let (numerator, denominator) = time_signature_at(&time_signatures, beats.max(0.0) as f32);
        let time_signature = format!("{numerator}/{denominator}");
        let play_core = self.core.clone();
        let play_state = self.playing.clone();
        let play_button = ButtonView::new(if playing { "Pause" } else { "Play" })
            .content(icon(if playing { "pause" } else { "play" }).frame(Some(24), Some(24)))
            .tooltip(if playing {
                "Pause playback"
            } else {
                "Start playback"
            })
            .action_id("transport.play")
            .primary()
            .on_press(move |_| {
                if let Some(core) = &play_core {
                    core.set_playing(true);
                }
                play_state.set(true);
            });

        let stop_core = self.core.clone();
        let stop_state = self.playing.clone();
        let stop_button = ButtonView::new("Stop")
            .content(icon("stop").frame(Some(24), Some(24)))
            .tooltip("Stop playback")
            .action_id("transport.stop")
            .secondary()
            .on_press(move |_| {
                if let Some(core) = &stop_core {
                    core.set_playing(false);
                }
                stop_state.set(false);
            });

        let rewind_core = self.core.clone();
        let rewind_button = ButtonView::new("Start")
            .content(icon("rewind").frame(Some(24), Some(24)))
            .tooltip("Return to the start of the arrangement")
            .action_id("transport.rewind")
            .secondary()
            .on_press(move |_| {
                if let Some(core) = &rewind_core {
                    core.set_playhead(core.beats_to_samples(0.0));
                }
            });

        let selected_track = self.piano_track.get();
        let record_armed = self
            .tracks
            .get()
            .iter()
            .find(|track| track.id == selected_track)
            .is_some_and(|track| track.record_armed);
        let record_core = self.core.clone();
        let record_tracks = self.tracks.clone();
        let record_status = self.status.clone();
        let record_button = {
            let button = ButtonView::new("Record")
                .content(icon("record").frame(Some(24), Some(24)))
                .tooltip("Arm or disarm the selected track for recording")
                .action_id("transport.record_arm")
                .on_press(move |_| {
                    let Some(core) = &record_core else { return };
                    if core.set_track_armed(selected_track, !record_armed) {
                        record_tracks.set(parse_arrange_tracks(
                            &core.get_project_layout_json(),
                            |samples| core.samples_to_beats(samples),
                        ));
                        record_status.set(if record_armed {
                            "TRACK DISARMED".to_owned()
                        } else {
                            "TRACK ARMED".to_owned()
                        });
                    }
                });
            if record_armed {
                button.primary()
            } else {
                button.secondary()
            }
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
                .content(icon("loop").frame(Some(24), Some(24)))
                .tooltip(if loop_on {
                    "Disable loop"
                } else {
                    "Enable loop"
                })
                .action_id("transport.loop")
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
                .content(icon("metronome").frame(Some(22), Some(22)))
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
            .content(View::HStack(vec![
                icon("settings").frame(Some(15), Some(15)),
                icon("chevron_down").frame(Some(10), Some(10)),
            ]))
            .small()
            .secondary()
            .tooltip("Open audio and device settings")
            .action_id("transport.audio_settings")
            .on_press(move |_| settings_page.set("PROJECT".to_owned()));

        let button_size = 40;
        let buttons = View::Stack {
            axis: ame_ui::view::StackAxis::Horizontal,
            spacing: 6,
            children: vec![
                View::from(rewind_button).frame(Some(button_size), Some(40)),
                View::from(play_button).frame(Some(button_size), Some(40)),
                View::from(stop_button).frame(Some(button_size), Some(40)),
                View::from(record_button).frame(Some(button_size), Some(40)),
                View::from(loop_button).frame(Some(button_size), Some(40)),
            ],
        }
        .frame(Some(224), Some(44));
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
        .frame(Some(120), Some(48));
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
        .frame(Some(72), Some(48));
        let tempo_control = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 0,
            children: vec![
                View::Caption("TEMPO".to_owned()).font_size(9),
                View::from(tempo_slider).frame(Some(64), Some(28)),
            ],
        }
        .frame(Some(64), Some(48));
        let signature = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 0,
            children: vec![
                View::Text(time_signature).font_size(16),
                View::Caption("SIG".to_owned()).font_size(9),
            ],
        }
        // "12/8" at 16px does not fit 36px.
        .frame(Some(48), Some(48));
        // Compact key notation ("Am", not "A min"): the long form wrapped
        // into two lines inside the 48px slot and painted over the card edge.
        let key = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 0,
            children: vec![
                View::Text("Am".to_owned()).font_size(14),
                View::Caption("KEY".to_owned()).font_size(9),
            ],
        }
        .frame(Some(40), Some(48));
        // Before the engine reports a rate the label showed "0 Hz"; show a
        // placeholder instead of a false number.
        let sample_rate_label = if sample_rate > 0.0 {
            format!("{sample_rate:.0} Hz")
        } else {
            "— Hz".to_owned()
        };
        // The whole row must fit the transport surface's content area
        // (surface width minus 28px of padding, 644px at the default
        // viewport). Anything wider gets flex-compressed and every readout
        // truncates, so the frames here sum to at most that budget.
        // Explicit spacing 0: View::HStack carries a default 10px gap which
        // added 80px here and flex-compressed every readout into ellipses
        // ("120.0" → "12…"). The spacers below own all separation.
        let transport = View::Stack {
            axis: ame_ui::view::StackAxis::Horizontal,
            spacing: 0,
            children: vec![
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
                View::Spacer.frame(Some(6), None),
                View::Caption(sample_rate_label)
                    .font_size(9)
                    .frame(Some(48), None),
            ],
        };
        let transport_accessories = View::HStack(vec![
            View::from(metro_button).frame(Some(30), Some(40)),
            View::Spacer.frame(Some(6), None),
            View::from(settings_button).frame(Some(36), Some(40)),
        ]);
        (transport, transport_accessories)
    }
}
