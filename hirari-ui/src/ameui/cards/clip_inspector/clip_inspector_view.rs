

impl HirariAmeApp {


    pub(crate) fn clip_inspector_view(&self) -> Option<View> {
        let tracks = self.tracks.get();
        // Clip inspector for the selected audio clip: fade in/out and
        // gain sliders, committing through the engine undo transactions
        // like the clip editor. MIDI clips have no region to edit.
        let inspector = self
            .selected_clip
            .get()
            .and_then(|(selected_track, selected_id)| {
                let clip = tracks
                    .iter()
                    .find(|track| track.id == selected_track)
                    .and_then(|track| track.clips.iter().find(|clip| clip.id == selected_id))?;
                if clip.midi || clip.id <= 0 {
                    return None;
                }
                let clip = clip.clone();
                let clip_fade_in = clip.fade_in;
                let clip_fade_out = clip.fade_out;
                let fade_core = self.core.clone();
                let fade_tracks = self.tracks.clone();
                // Arrange lock or a locked clip disables the clip's
                // scalar editors (fade durations, fade shapes, gain):
                // the core scalar policy refuses ClipGain/Fades/
                // FadeShapes on a locked region, and the fade-shape
                // buttons below already gated on `clip.locked` — the
                // duration/gain sliders now share that gate instead of
                // engaging a drag the core silently refuses.
                let scalar_edit_locked = self.arrange_locked.get() || clip.locked;
                let fade_in = SliderView::new(clip.fade_in, 0.0, 1.0)
                    .action_id(format!("clip.fade_in.{}", clip.id))
                    .disabled(scalar_edit_locked)
                    .on_release(move |value| {
                        if scalar_edit_locked {
                            return;
                        }
                        let Some(core) = &fade_core else { return };
                        core.begin_undo_transaction("Set Selected Clip Fades");
                        let accepted = core.set_region_fades(
                            selected_track,
                            clip.id as u32,
                            value,
                            clip_fade_out,
                        );
                        if accepted {
                            let _ = core.end_undo_transaction();
                            fade_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                        } else {
                            let _ = core.abort_undo_transaction();
                        }
                    });
                let fade_out_core = self.core.clone();
                let fade_out_tracks = self.tracks.clone();
                let fade_out = SliderView::new(clip.fade_out, 0.0, 1.0)
                    .action_id(format!("clip.fade_out.{}", clip.id))
                    .disabled(scalar_edit_locked)
                    .on_release(move |value| {
                        if scalar_edit_locked {
                            return;
                        }
                        let Some(core) = &fade_out_core else { return };
                        core.begin_undo_transaction("Set Selected Clip Fades");
                        let accepted = core.set_region_fades(
                            selected_track,
                            clip.id as u32,
                            clip_fade_in,
                            value,
                        );
                        if accepted {
                            let _ = core.end_undo_transaction();
                            fade_out_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                        } else {
                            let _ = core.abort_undo_transaction();
                        }
                    });
                // Fade-shape cyclers: one press advances one edge's shape
                // (preserving the other edge) in a single undo transaction,
                // like the duration sliders above. A core refusal aborts the
                // transaction and reports through transport feedback — never
                // silently. Locked arrange/clip or a missing engine disables.
                let clip_id = clip.id as u32;
                let fade_shape_disabled = scalar_edit_locked || self.core.is_none();
                let fade_shape_button = |is_in: bool| {
                    let core = self.core.clone();
                    let tracks = self.tracks.clone();
                    let feedback = self.transport_feedback.clone();
                    let current = if is_in {
                        clip.fade_in_shape
                    } else {
                        clip.fade_out_shape
                    };
                    let other = if is_in {
                        clip.fade_out_shape
                    } else {
                        clip.fade_in_shape
                    };
                    let edge = if is_in { "in" } else { "out" };
                    ButtonView::new(format!(
                        "{}: {}",
                        edge.to_uppercase(),
                        fade_shape_name(current)
                    ))
                    .small()
                    .secondary()
                    .tooltip(format!(
                        "FADE {edge} SHAPE · click to cycle (Linear, S-Curve, Exponential, Equal Power)"
                    ))
                    .action_id(format!("clip.fade_{edge}_shape.{clip_id}"))
                    .disabled(fade_shape_disabled)
                    .on_press(move |_| {
                        let Some(core) = &core else {
                            feedback.set(Some(
                                "Fade shape unavailable: no engine".to_owned(),
                            ));
                            return;
                        };
                        let next = next_fade_shape(current);
                        let (in_shape, out_shape) = if is_in {
                            (next, other)
                        } else {
                            (other, next)
                        };
                        core.begin_undo_transaction("Set Selected Clip Fade Shapes");
                        if core.set_region_fade_shapes(selected_track, clip_id, in_shape, out_shape)
                        {
                            let ended = end_undo_checked(&core, "Fade shape", |msg| {
                                feedback.set(Some(msg))
                            });
                            tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                            if ended {
                                feedback.set(Some(format!(
                                    "Fade {edge} shape: {}",
                                    fade_shape_name(next)
                                )));
                            }
                        } else {
                            let _ = abort_undo_checked(&core, "Fade shape", |msg| {
                                feedback.set(Some(format!(
                                    "Fade {edge} shape change rejected · {msg}"
                                )));
                            });
                        }
                    })
                };
                let fade_in_shape = fade_shape_button(true);
                let fade_out_shape = fade_shape_button(false);
                let gain_core = self.core.clone();
                let gain_tracks = self.tracks.clone();
                let gain = SliderView::new(clip.gain, 0.0, 2.0)
                    .action_id(format!("clip.gain.{}", clip.id))
                    .disabled(scalar_edit_locked)
                    .on_release(move |value| {
                        if scalar_edit_locked {
                            return;
                        }
                        let Some(core) = &gain_core else { return };
                        core.begin_undo_transaction("Set Selected Clip Gain");
                        let accepted = core.set_region_gain(
                            selected_track,
                            clip.id as u32,
                            value.clamp(0.0, 2.0),
                        );
                        if accepted {
                            let _ = core.end_undo_transaction();
                            gain_tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                        } else {
                            let _ = core.abort_undo_transaction();
                        }
                    });
                let selected = self.selected_clip.clone();
                let track_view = ButtonView::new("Track")
                    .content(View::Text("Track".to_owned()))
                    .small()
                    .secondary()
                    .action_id("inspector.track")
                    .on_press(move |_| selected.set(None));
                let field = |caption: &str, control: View| {
                    View::VStack(vec![View::Caption(caption.to_owned()), control])
                };
                Some(View::VStack(vec![
                    View::HStack(vec![icon("waveform"), track_view.into()]),
                    View::Text(clip.name.clone()).font_size(13),
                    field("Fade In", fade_in.into()),
                    field("Fade Out", fade_out.into()),
                    field("Fade In Shape", fade_in_shape.into()),
                    field("Fade Out Shape", fade_out_shape.into()),
                    field("Gain", gain.into()),
                ]))
            });

        inspector
    }

}
