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
        .frame(Some(234), Some(44));
        let position = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 0,
            children: vec![
                View::Text(musical_position).font_size(23),
                View::Caption("BAR · BEAT · TICK".to_owned()).font_size(9),
            ],
        }
        .frame(Some(108), Some(48));
        let tempo_value = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 0,
            children: vec![
                View::Text(format!("{tempo:.3}")).font_size(18),
                View::Caption("BPM".to_owned()).font_size(9),
            ],
        }
        .frame(Some(78), Some(48));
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
        .frame(Some(36), Some(48));
        let key = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 0,
            children: vec![
                View::Text("A min".to_owned()).font_size(14),
                View::Caption("KEY".to_owned()).font_size(9),
            ],
        }
        .frame(Some(46), Some(48));
        let transport = View::HStack(vec![
            buttons,
            View::Spacer.frame(Some(36), None),
            position,
            View::Spacer.frame(Some(0), None),
            tempo_control,
            tempo_value,
            signature,
            key,
            View::Caption(format!("{sample_rate:.0} Hz"))
                .font_size(9)
                .frame(Some(48), None),
        ]);
        let transport_accessories = View::HStack(vec![
            View::from(metro_button).frame(Some(30), Some(40)),
            View::Spacer.frame(Some(6), None),
            View::from(settings_button).frame(Some(36), Some(40)),
        ]);
        (transport, transport_accessories)
    }
}
