//! View cards for the AmeUI shell.
use crate::ameui::*;

/// Applies the SYNC GROUP field text (trimmed `u32`, 0=unlinked).
/// Unparseable text is rejected with feedback and leaves the engine
/// region and the tracks mirror untouched; a valid id goes through
/// `set_region_sync_group` and refreshes the mirror only on success,
/// exactly as the inline submit did before.
fn apply_sync_group_text(
    core: &Option<std::rc::Rc<HirariCore>>,
    tracks: &State<Vec<crate::ui_shared::arrange_model::ArrangeTrack>>,
    feedback: &State<Option<String>>,
    track_id: u32,
    clip_id: u32,
    raw_text: &str,
) -> bool {
    let group = match raw_text.trim().parse::<u32>() {
        Ok(group) => group,
        Err(_) => {
            feedback.set(Some(
                "Sync group rejected: enter a whole number (0=unlinked)".to_owned(),
            ));
            return false;
        }
    };
    let Some(core) = core.as_ref() else {
        return false;
    };
    let report = feedback.clone();
    if !engine_checked(
        core.set_region_sync_group(track_id, clip_id, group),
        "Set sync group",
        move |msg| report.set(Some(msg)),
    ) {
        return false;
    }
    tracks.set(HirariAmeApp::read_arrange_tracks(core));
    true
}

impl HirariAmeApp {
    pub(crate) fn flex_card_view(&self) -> View {
        // Flex & Pitch card (P8): warp/pitch preservation + sync group + sync-group quantize.
        let flex_card = if let Some((track_id, clip_id)) = self.selected_clip.get() {
            let clips = self
                .tracks
                .get()
                .iter()
                .find(|track| track.id == track_id)
                .map(|track| track.clips.clone())
                .unwrap_or_default();
            let selected_clip = clips.iter().find(|clip| clip.id == clip_id).cloned();
            let clip_is_audio = selected_clip
                .as_ref()
                .map(|clip| !clip.midi)
                .unwrap_or(false);
            if clip_is_audio {
                let preserve_current = selected_clip
                    .as_ref()
                    .map(|clip| clip.pitch_preserve_warp)
                    .unwrap_or(false);
                let preserve_core = self.core.clone();
                let preserve_refresh = self.tracks.clone();
                let preserve_feedback = self.transport_feedback.clone();
                let preserve_button = CheckboxView::new("Preserve pitch (WSOLA)", preserve_current)
                    .action_id("flex.preserve_pitch")
                    .on_toggle(move |next| {
                        if let Some(core) = &preserve_core {
                            let report = preserve_feedback.clone();
                            if engine_checked(
                                core.set_region_pitch_preserve_warp(track_id, clip_id as u32, next),
                                "Set pitch preserve warp",
                                move |msg| report.set(Some(msg)),
                            ) {
                                preserve_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                            }
                        }
                    });
                let warp_value = selected_clip
                    .as_ref()
                    .map(|clip| clip.warp_ratio.clamp(0.5, 2.0))
                    .unwrap_or(1.0);
                let warp_core = self.core.clone();
                let warp_refresh = self.tracks.clone();
                let warp_feedback = self.transport_feedback.clone();
                let warp_slider = SliderView::new(warp_value as f32, 0.5, 2.0)
                    .action_id("flex.warp_ratio")
                    .on_change(move |value| {
                        if let Some(core) = &warp_core {
                            let clamped = value.clamp(0.5, 2.0) as f64;
                            let report = warp_feedback.clone();
                            if engine_checked(
                                core.set_region_warp_ratio(track_id, clip_id as u32, clamped),
                                "Set warp ratio",
                                move |msg| {
                                    if report.get().as_deref() != Some(msg.as_str()) {
                                        report.set(Some(msg));
                                    }
                                },
                            ) {
                                warp_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                            }
                        }
                    });
                let pitch_value = selected_clip
                    .as_ref()
                    .map(|clip| clip.pitch_semitones.clamp(-24.0, 24.0))
                    .unwrap_or(0.0);
                let pitch_core = self.core.clone();
                let pitch_refresh = self.tracks.clone();
                let pitch_feedback = self.transport_feedback.clone();
                let pitch_slider = SliderView::new(pitch_value, -24.0, 24.0)
                    .action_id("flex.pitch_semitones")
                    .on_change(move |value| {
                        if let Some(core) = &pitch_core {
                            let report = pitch_feedback.clone();
                            if engine_checked(
                                core.set_region_pitch_semitones(track_id, clip_id as u32, value),
                                "Set flex pitch",
                                move |msg| {
                                    if report.get().as_deref() != Some(msg.as_str()) {
                                        report.set(Some(msg));
                                    }
                                },
                            ) {
                                pitch_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                            }
                        }
                    });
                let sync_value = selected_clip
                    .as_ref()
                    .map(|clip| clip.sync_group.to_string())
                    .unwrap_or_else(|| "0".to_owned());
                let sync_text = self.flex_sync_group_text.clone();
                let sync_text_submit = self.flex_sync_group_text.clone();
                let sync_apply_core = self.core.clone();
                let sync_refresh = self.tracks.clone();
                let sync_feedback = self.transport_feedback.clone();
                let sync_field = TextFieldView::new(sync_value, "sync group id (0=unlinked)")
                    .change_action_id("flex.sync.text")
                    .submit_action_id("flex.sync.apply")
                    .on_change(move |value| {
                        sync_text.set(value);
                    })
                    .on_submit(move || {
                        let _ = apply_sync_group_text(
                            &sync_apply_core,
                            &sync_refresh,
                            &sync_feedback,
                            track_id,
                            clip_id as u32,
                            &sync_text_submit.get(),
                        );
                    });
                const GRID_NAMES: [&str; 13] = [
                    "1/4", "1/8", "1/16", "1/32", "1/64", "1/4T", "1/8T", "1/16T", "1/32T", "1/4D",
                    "1/8D", "1/16D", "1/32D",
                ];
                let grid_state = self.flex_quantize_grid.clone();
                let grid_label = GRID_NAMES
                    .get(self.flex_quantize_grid.get() as usize)
                    .copied()
                    .unwrap_or("1/16");
                let grid_button = ButtonView::new(format!("GRID {grid_label}"))
                    .action_id("flex.grid.cycle")
                    .secondary()
                    .on_press(move |_| {
                        grid_state.set((grid_state.get() + 1) % GRID_NAMES.len() as u32);
                    });
                let strength_state = self.flex_quantize_strength.clone();
                let strength_slider = SliderView::new(strength_state.get(), 0.0, 1.0)
                    .action_id("flex.quant.strength")
                    .on_change(move |value| {
                        strength_state.set(value.clamp(0.0, 1.0));
                    });
                let swing_state = self.flex_quantize_swing.clone();
                let swing_slider = SliderView::new(swing_state.get(), -1.0, 1.0)
                    .action_id("flex.quant.swing")
                    .on_change(move |value| {
                        swing_state.set(value.clamp(-1.0, 1.0));
                    });
                let quant_core = self.core.clone();
                let quant_refresh = self.tracks.clone();
                let quant_feedback = self.transport_feedback.clone();
                let quant_strength = self.flex_quantize_strength.clone();
                let quant_grid = self.flex_quantize_grid.clone();
                let quant_swing = self.flex_quantize_swing.clone();
                let quantize_button = ButtonView::new("QUANTIZE SYNC GROUP")
                    .action_id("flex.quantize")
                    .primary()
                    .on_press(move |_| {
                        if let Some(core) = &quant_core {
                            let report = quant_feedback.clone();
                            if engine_checked(
                                core.quantize_region_sync_group(
                                    track_id,
                                    clip_id as u32,
                                    quant_strength.get(),
                                    quant_grid.get() as u8,
                                    quant_swing.get(),
                                ),
                                "Quantize sync group",
                                move |msg| report.set(Some(msg)),
                            ) {
                                quant_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                            }
                        }
                    });
                let groove_name = self
                    .groove_templates
                    .get()
                    .iter()
                    .find(|groove| groove.id == self.groove_selected.get())
                    .map(|groove| groove.name.clone())
                    .unwrap_or_else(|| "NONE".to_owned());
                let groove_cycle_selected = self.groove_selected.clone();
                let groove_cycle_templates = self.groove_templates.clone();
                let groove_cycler = ButtonView::new(groove_name)
                    .action_id("flex.groove.cycle")
                    .secondary()
                    .tooltip("Cycle the selected groove template (NONE, then each template)")
                    .on_press(move |_| {
                        let ids: Vec<u32> = groove_cycle_templates
                            .get()
                            .iter()
                            .map(|groove| groove.id)
                            .collect();
                        let next =
                            match ids.iter().position(|id| *id == groove_cycle_selected.get()) {
                                Some(index) if index + 1 < ids.len() => ids[index + 1],
                                Some(_) => 0,
                                None => ids.first().copied().unwrap_or(0),
                            };
                        groove_cycle_selected.set(next);
                    });
                let mut groove_row: Vec<View> =
                    vec![View::Caption("GROOVE".to_owned()), groove_cycler.into()];
                if self.groove_selected.get() != 0 {
                    let groove_quant_core = self.core.clone();
                    let groove_quant_refresh = self.tracks.clone();
                    let groove_quant_feedback = self.transport_feedback.clone();
                    let groove_quant_strength = self.flex_quantize_strength.clone();
                    let groove_quant_grid = self.flex_quantize_grid.clone();
                    let groove_quant_id = self.groove_selected.clone();
                    let quantize_groove_button = ButtonView::new("QUANTIZE GROOVE")
                        .action_id("flex.quantize_groove")
                        .primary()
                        .tooltip("Quantize this clip's sync group with the selected groove")
                        .on_press(move |_| {
                            if let Some(core) = &groove_quant_core {
                                let groove_id = groove_quant_id.get();
                                if groove_id == 0 {
                                    return;
                                }
                                let report = groove_quant_feedback.clone();
                                if engine_checked(
                                    core.quantize_region_sync_group_with_groove(
                                        track_id,
                                        clip_id as u32,
                                        groove_id,
                                        groove_quant_strength.get(),
                                        groove_quant_grid.get() as u8,
                                    ),
                                    "Quantize groove",
                                    move |msg| report.set(Some(msg)),
                                ) {
                                    groove_quant_refresh
                                        .set(HirariAmeApp::read_arrange_tracks(&core));
                                }
                            }
                        });
                    groove_row.push(quantize_groove_button.into());
                }
                // Hitpoint quantize needs no template selection: the
                // peaks are the clip's own stored hitpoints.
                let hitpoint_count = self
                    .core
                    .as_ref()
                    .map(|core| core.region_hitpoints(track_id, clip_id as u32).len())
                    .unwrap_or(0);
                let hitpoint_core = self.core.clone();
                let hitpoint_refresh = self.tracks.clone();
                let hitpoint_feedback = self.transport_feedback.clone();
                let hitpoint_strength = self.flex_quantize_strength.clone();
                let hitpoint_grid = self.flex_quantize_grid.clone();
                let hitpoint_swing = self.flex_quantize_swing.clone();
                let quantize_hitpoints_button = ButtonView::new("QUANTIZE HITPOINTS")
                    .action_id("flex.quantize_hitpoints")
                    .secondary()
                    .disabled(self.core.is_none() || hitpoint_count == 0)
                    .tooltip("Quantize this clip's sync group to its stored hitpoints")
                    .on_press(move |_| {
                        if let Some(core) = &hitpoint_core {
                            let report = hitpoint_feedback.clone();
                            if engine_checked(
                                core.quantize_region_sync_group_with_hitpoints(
                                    track_id,
                                    clip_id as u32,
                                    hitpoint_strength.get(),
                                    hitpoint_grid.get() as u8,
                                    hitpoint_swing.get(),
                                ),
                                "Quantize hitpoints",
                                move |msg| report.set(Some(msg)),
                            ) {
                                hitpoint_refresh.set(HirariAmeApp::read_arrange_tracks(&core));
                            }
                        }
                    });
                groove_row.push(quantize_hitpoints_button.into());
                // Audio Alignment: the first selected audio clip is the
                // reference; the other selected audio clips are targets.
                // Analysis is an engine job, and ALIGN APPLY is enabled
                // only once the job reports READY.
                let multiple = self.selected_clips.get();
                let selection_list: Vec<(u32, i32)> = if multiple.is_empty() {
                    self.selected_clip.get().into_iter().collect()
                } else {
                    multiple
                };
                let tracks_snapshot = self.tracks.get();
                let mut align_pairs: Vec<(u32, u32)> = Vec::new();
                for (selection_track, selection_clip) in selection_list {
                    if selection_clip <= 0 {
                        continue;
                    }
                    let pair = (selection_track, selection_clip as u32);
                    let audio = tracks_snapshot
                        .iter()
                        .find(|item| item.id == selection_track)
                        .and_then(|item| item.clips.iter().find(|clip| clip.id == selection_clip))
                        .is_some_and(|clip| !clip.midi);
                    if audio && !align_pairs.contains(&pair) {
                        align_pairs.push(pair);
                    }
                }
                let align_row = if align_pairs.len() >= 2 {
                    let (reference_track, reference_region) = align_pairs[0];
                    let targets: Vec<(u32, u32)> = align_pairs[1..].to_vec();
                    let status = self.core.as_ref().map_or(0, |core| {
                        core.region_alignment_status(reference_track, reference_region)
                    });
                    let status_label = match status {
                        1 => "ALIGNING",
                        2 => "ALIGN READY",
                        3 => "ALIGNED",
                        4 => "ALIGN FAILED",
                        _ => "ALIGN IDLE",
                    };
                    let align_core = self.core.clone();
                    let align_feedback = self.transport_feedback.clone();
                    let align_targets = targets.clone();
                    let align_button = ButtonView::new("ALIGN TO REFERENCE")
                        .action_id("flex.align_to_reference")
                        .secondary()
                        .disabled(self.core.is_none())
                        .tooltip("Align the other selected audio clips to the first selected clip (phase-refined warp markers)")
                        .on_press(move |_| {
                            let Some(core) = &align_core else { return };
                            align_feedback.set(Some(
                                if core.align_regions_to_reference(
                                    reference_track,
                                    reference_region,
                                    &align_targets,
                                ) {
                                    "ALIGN ANALYZING".to_owned()
                                } else {
                                    "ALIGN REJECTED".to_owned()
                                },
                            ));
                        });
                    let apply_core = self.core.clone();
                    let apply_feedback = self.transport_feedback.clone();
                    let apply_refresh = self.tracks.clone();
                    let apply_button = ButtonView::new("ALIGN APPLY")
                        .action_id("flex.align_apply")
                        .secondary()
                        .disabled(self.core.is_none() || status != 2)
                        .tooltip("Apply the ready alignment markers in one undo step")
                        .on_press(move |_| {
                            let Some(core) = &apply_core else { return };
                            if core.finalize_region_alignment(reference_track, reference_region) {
                                apply_feedback.set(Some("ALIGN APPLIED".to_owned()));
                                apply_refresh.set(HirariAmeApp::read_arrange_tracks(core));
                            } else {
                                apply_feedback.set(Some("ALIGN APPLY FAILED".to_owned()));
                            }
                        });
                    Some(View::HStack(vec![
                        View::Caption(format!("AUDIO ALIGN · {status_label}")),
                        align_button.into(),
                        apply_button.into(),
                    ]))
                } else {
                    None
                };
                let mut flex_rows = vec![
                    View::HStack(vec![icon("pitch"), View::Text("FLEX & PITCH".to_owned()).font_size(13).weight(ame_ui::view::TextWeight::Bold)]),
                    View::HStack(vec![
                        View::Caption("MODE".to_owned()),
                        preserve_button.into(),
                    ]),
                    View::HStack(groove_row),
                    View::HStack(vec![View::Caption("SPEED".to_owned()), warp_slider.into()]),
                    View::HStack(vec![View::Caption("PITCH".to_owned()), pitch_slider.into()]),
                    View::HStack(vec![
                        View::Caption("SYNC GROUP".to_owned()),
                        sync_field.into(),
                    ]),
                    View::HStack(vec![
                        View::Caption("QUANT STR".to_owned()),
                        strength_slider.into(),
                    ]),
                    View::HStack(vec![View::Caption("GRID".to_owned()), grid_button.into()]),
                    View::HStack(vec![View::Caption("SWING".to_owned()), swing_slider.into()]),
                    View::HStack(vec![quantize_button.into()]),
                ];
                if let Some(row) = align_row {
                    flex_rows.push(row);
                }
                View::Card(vec![View::VStack(flex_rows)])
            } else {
                View::Card(vec![View::HStack(vec![View::Caption(
                    "Flex & Pitch edits require an Audio or Vocal region selected.".to_owned(),
                )])])
            }
        } else {
            View::Card(vec![readable_caption(
                "Select an audio clip to edit Flex Pitch.",
            )])
        };

        flex_card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groove_quantize_sync_group_succeeds_on_selected_audio_clip() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("resources/demo_audio/drums_short.wav");
                assert!(core.add_region_at_beat(track, media.to_str().unwrap(), 0.0));
                assert!(core.upsert_groove(
                    hirari_core_bridge::project_contracts::GrooveMapContract {
                        id: 7,
                        name: "Test groove".to_owned(),
                        points: vec![
                            hirari_core_bridge::project_contracts::GroovePointContract {
                                source_tick: 0,
                                tick_offset: 120,
                                velocity_mult: 1.0,
                            },
                            hirari_core_bridge::project_contracts::GroovePointContract {
                                source_tick: 960,
                                tick_offset: -120,
                                velocity_mult: 1.0,
                            },
                        ],
                        length_ticks: 0,
                    }
                ));
                app.show_genesis.set(false);
                app.workspace_screen.set("AUDIO".to_owned());
                app.refresh_arrange_state(&core);
                assert_eq!(
                    app.groove_templates.get().len(),
                    1,
                    "poll must mirror the seeded groove template"
                );
                let clip_id = {
                    let tracks = app.tracks.get();
                    tracks
                        .iter()
                        .find(|item| item.id == track)
                        .and_then(|item| item.clips.first())
                        .map(|clip| clip.id)
                        .expect("audio clip must exist")
                };
                assert!(clip_id > 0);
                app.selected_clip.set(Some((track, clip_id)));
                // The page scroll view sizes its clip from this state,
                // which the harness viewport alone does not update;
                // match it to the harness height below.
                app.viewport_height.set(1400);

                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1400,
                    },
                )
                .unwrap();
                // The flex card sits below the fold of the AUDIO page's
                // scroll view (after the tall audio-edit card), so its
                // buttons are culled from the retained layout until the
                // page is scrolled down to them.
                assert!(harness.scroll_at(800.0, 600.0, 0.0, -300.0, false).unwrap());
                let cycler = harness
                    .find_button_by_action("flex.groove.cycle")
                    .expect("flex groove cycler must paint");
                assert!(harness.click_button(cycler).unwrap());
                assert_eq!(harness.app().groove_selected.get(), 7);
                harness.refresh().unwrap();

                harness.app().transport_feedback.set(None);
                let quantize = harness
                    .find_button("QUANTIZE GROOVE")
                    .expect("quantize groove button must paint once a groove is selected");
                assert!(harness.click_button(quantize).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get(),
                    None,
                    "quantize groove must succeed without FAILED feedback"
                );
                assert_ne!(
                    core.region_quantize_status(track, clip_id as u32),
                    0,
                    "quantize groove job must have started on the engine"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn sync_group_text_rejects_invalid_input_and_applies_valid() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("resources/demo_audio/drums_short.wav");
                assert!(core.add_region_at_beat(track, media.to_str().unwrap(), 0.0));
                app.show_genesis.set(false);
                app.workspace_screen.set("AUDIO".to_owned());
                app.refresh_arrange_state(&core);
                let clip_id = {
                    let tracks = app.tracks.get();
                    tracks
                        .iter()
                        .find(|item| item.id == track)
                        .and_then(|item| item.clips.first())
                        .map(|clip| clip.id)
                        .expect("audio clip must exist")
                };
                assert!(clip_id > 0);
                let sync_group = |app: &HirariAmeApp| -> u32 {
                    app.tracks
                        .get()
                        .iter()
                        .find(|item| item.id == track)
                        .and_then(|item| item.clips.iter().find(|clip| clip.id == clip_id))
                        .map(|clip| clip.sync_group)
                        .expect("audio clip must exist in mirror")
                };
                let before = sync_group(&app);

                // Unparseable text: refused with the reason in the
                // feedback, engine region and mirror unchanged.
                for invalid in ["abc", "", "-1", "1.5"] {
                    app.transport_feedback.set(None);
                    assert!(!apply_sync_group_text(
                        &app.core,
                        &app.tracks,
                        &app.transport_feedback,
                        track,
                        clip_id as u32,
                        invalid,
                    ));
                    assert_eq!(
                        app.transport_feedback.get().as_deref(),
                        Some("Sync group rejected: enter a whole number (0=unlinked)")
                    );
                    assert_eq!(sync_group(&app), before);
                }

                // Valid text (trimmed, as before): applied and mirrored.
                assert!(apply_sync_group_text(
                    &app.core,
                    &app.tracks,
                    &app.transport_feedback,
                    track,
                    clip_id as u32,
                    " 5 ",
                ));
                assert_eq!(sync_group(&app), 5);
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn alignment_buttons_analyze_and_apply_to_the_reference_clip() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let reference_track = core.add_audio_track();
                let target_track = core.add_audio_track();
                assert_ne!(reference_track, 0);
                assert_ne!(target_track, 0);
                let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("resources/demo_audio/drums_short.wav");
                assert!(core.add_region_at_beat(reference_track, media.to_str().unwrap(), 0.0));
                assert!(core.add_region_at_beat(target_track, media.to_str().unwrap(), 0.0));
                app.show_genesis.set(false);
                app.workspace_screen.set("AUDIO".to_owned());
                app.refresh_arrange_state(&core);
                let clip_on = |track: u32| -> i32 {
                    app.tracks
                        .get()
                        .iter()
                        .find(|item| item.id == track)
                        .and_then(|item| item.clips.first())
                        .map(|clip| clip.id)
                        .expect("audio clip must exist")
                };
                let reference_clip = clip_on(reference_track);
                let target_clip = clip_on(target_track);
                assert!(reference_clip > 0 && target_clip > 0);
                app.selected_clip
                    .set(Some((reference_track, reference_clip)));
                app.selected_clips.set(vec![
                    (reference_track, reference_clip),
                    (target_track, target_clip),
                ]);
                // The AUDIO page's wrapped edit card is taller; give the
                // harness room for the Flex card below it.
                app.viewport_height.set(1760);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1760,
                    },
                )
                .unwrap();
                assert!(harness.scroll_at(800.0, 600.0, 0.0, -300.0, false).unwrap());
                let align = harness
                    .find_button_by_action("flex.align_to_reference")
                    .expect("align button must paint for two selected audio clips");
                assert!(harness.click_button(align).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("ALIGN ANALYZING")
                );
                let mut status = 0;
                for _ in 0..500 {
                    status = core.region_alignment_status(reference_track, reference_clip as u32);
                    if status == 2 || status == 4 {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                assert_eq!(status, 2, "alignment analysis must reach READY");
                harness.refresh().unwrap();
                let apply = harness
                    .find_button_by_action("flex.align_apply")
                    .expect("apply button must paint once alignment is ready");
                assert!(harness.click_button(apply).unwrap());
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some("ALIGN APPLIED")
                );
                assert_eq!(
                    core.region_alignment_status(reference_track, reference_clip as u32),
                    3
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
