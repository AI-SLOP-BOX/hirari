//! View cards for the AmeUI shell.
use crate::ameui::*;

/// One comp segment row parsed from `comping_snapshot_json` (`current_comp`).
/// The arrange canvas paints one sub-lane row per take inside the clip body
/// (`shell/draw_arrange.rs`, partitioned by `comp_take_rows`) and commits a
/// drag-to-swipe through the same `swipe_comp_take_region` core call, so
/// this card is the segment-exact surface: it lists the active segments and
/// offers each one to every take as a `SWIPE #<take> <start>..<end>` button
/// (also the path when a squashed lane's rows stay below the gesture's
/// hit-test floor).
#[derive(Clone, Debug, PartialEq, Eq)]
struct CompSegmentRow {
    take_id: u32,
    start: u64,
    len: u64,
    crossfade_samples: u32,
}

impl CompSegmentRow {
    fn end(&self) -> u64 {
        self.start.saturating_add(self.len)
    }
}

/// Parses the active comp segments from a comping snapshot, tolerating the
/// empty/malformed states the poll path already tolerates.
fn parse_comp_segments(snapshot: &str) -> Vec<CompSegmentRow> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(snapshot) else {
        return Vec::new();
    };
    let Some(segments) = value.get("current_comp").and_then(|comp| comp.as_array()) else {
        return Vec::new();
    };
    segments
        .iter()
        .filter_map(|segment| {
            let len = segment.get("len")?.as_u64()?;
            if len == 0 {
                return None;
            }
            Some(CompSegmentRow {
                take_id: u32::try_from(segment.get("take_id")?.as_u64()?).ok()?,
                start: segment.get("start")?.as_u64()?,
                len,
                crossfade_samples: u32::try_from(
                    segment
                        .get("crossfade_samples")
                        .and_then(|value| value.as_u64())
                        .unwrap_or(0)
                        .min(u64::from(u32::MAX)),
                )
                .unwrap_or(0),
            })
        })
        .collect()
}

/// The single commit path behind every range-swipe button: assign `take_id`
/// to the absolute sample range `[start_sample, end_sample)` through the
/// Core's `swipe_comp_take_region` (one comping-history entry, so one undo
/// restores the pre-swipe segments). The caller passes the clicked
/// segment's own crossfade so the new boundary keeps its fade character.
fn commit_comp_swipe(
    core: &HirariCore,
    take_id: u32,
    start_sample: u64,
    end_sample: u64,
    crossfade_samples: u32,
) -> bool {
    core.swipe_comp_take_region(take_id, start_sample, end_sample, crossfade_samples)
}

impl HirariAmeApp {
    pub(crate) fn comping_card_view(&self) -> View {
        // COMPING card (P10): take list from comping_snapshot_json, crossfade
        // slider wired to set_comp_crossfade_normalized, and per-take SELECT
        // (select_comp_take) wiring into the engine's undo/notification path.
        let comp_crossfade = self.comp_crossfade.clone();
        let comp_crossfade_ref = self.core.clone();
        let comp_crossfade_feedback = self.transport_feedback.clone();
        let comp_crossfade_slider = SliderView::new(self.comp_crossfade.get(), 0.0, 1.0)
            .action_id("comping.crossfade")
            .on_change(move |value| {
                let clamped = value.clamp(0.0, 1.0);
                let previous = comp_crossfade.get();
                let applied = comp_crossfade_ref
                    .as_ref()
                    .is_some_and(|core| core.set_comp_crossfade_normalized(clamped));
                if applied {
                    comp_crossfade.set(clamped);
                } else {
                    comp_crossfade.set(previous);
                    comp_crossfade_feedback
                        .set(Some("Comp crossfade could not be applied".to_owned()));
                }
            });
        let comp_takes = self.comping_takes.get();
        let mut comp_rows: Vec<View> = Vec::with_capacity(comp_takes.len() + 3);
        comp_rows.push(View::HStack(vec![
            icon("comping"),
            View::Text("COMPING".to_owned()).font_size(13).weight(ame_ui::view::TextWeight::Bold),
        ]));
        comp_rows.push(View::HStack(vec![
            icon("waveform"),
            View::Caption("CROSSFADE".to_owned()),
            View::from(comp_crossfade_slider).with_accessibility_name("Comp crossfade"),
        ]));
        // FLATTEN: render the current comp (Core-side in
        // `flatten_comp_to_region`) to a new, non-destructive audio region
        // on the comp track at the comp start, inside one Core undo
        // transaction — the card must not nest a second transaction around
        // it. Disabled while locked or when the comp has no segments.
        let comp_segments = self
            .core
            .as_ref()
            .map(|core| parse_comp_segments(&core.comping_snapshot_json()))
            .unwrap_or_default();
        let comp_segment_count = comp_segments.len();
        let flatten_core = self.core.clone();
        let flatten_feedback = self.transport_feedback.clone();
        let flatten_project_path = self.project_path.borrow().clone();
        let flatten_button = ButtonView::new("FLATTEN")
            .action_id("comping.flatten")
            .tooltip("Render the current comp to a new audio region")
            .secondary()
            .disabled(comp_segment_count == 0 || self.arrange_locked.get())
            .on_press(move |_| {
                if let Some(core) = &flatten_core {
                    let frames = core.flatten_comp_to_region(0, flatten_project_path.as_deref());
                    let report = flatten_feedback.clone();
                    if engine_checked(frames.is_some(), "Flatten comp", move |msg| {
                        report.set(Some(msg))
                    }) {
                        if let Some(frames) = frames {
                            flatten_feedback.set(Some(format!("COMP FLATTENED: {frames} frames")));
                        }
                    }
                }
            });
        comp_rows.push(View::HStack(vec![flatten_button.into()]));
        // Segment boundaries the SWIPE buttons below assign ranges between:
        // clicking a segment at its start assigns that take from the segment
        // start to the next segment boundary (or the clip end).
        for segment in &comp_segments {
            comp_rows.push(View::Caption(format!(
                "SEG {}..{} · TAKE #{}",
                segment.start,
                segment.end(),
                segment.take_id
            )));
        }
        if comp_takes.is_empty() {
            comp_rows.push(readable_caption(
                "No takes yet. Record audio to create a take lane.",
            ));
        } else {
            for take in comp_takes {
                let take_id = take.id;
                let take_name = take.name.clone();
                let take_span = take.end_sample.saturating_sub(take.start_sample) as f64
                    / take.start_sample.max(1) as f64;
                let _ = take_span;
                let select_core = self.core.clone();
                let select_feedback = self.transport_feedback.clone();
                let select_button = ButtonView::new(format!("SELECT #{take_id} {take_name}"))
                    .action_id(format!("comping.select.{take_id}"))
                    .secondary()
                    .on_press(move |_| {
                        if let Some(core) = &select_core {
                            let report = select_feedback.clone();
                            engine_checked(
                                core.select_comp_take(take_id),
                                "Select comp take",
                                move |msg| report.set(Some(msg)),
                            );
                        }
                    });
                comp_rows.push(View::HStack(vec![select_button.into()]));
                // Range comping (Cubase lane-click semantics): one SWIPE
                // button per existing segment assigns this take to exactly
                // that segment's sample range via
                // `swipe_comp_take_region`, leaving every other segment's
                // take untouched. SELECT above stays the coarse fallback
                // that rewrites every segment to this take. A button is
                // disabled while locked, when the segment already belongs
                // to this take, or when the segment lies outside this
                // take's span (the Core would refuse it).
                for segment in &comp_segments {
                    let segment_start = segment.start;
                    let segment_end = segment.end();
                    let range_fits_take = segment_start >= take.start_sample
                        && (take.end_sample == 0 || segment_end <= take.end_sample);
                    let swipe_core = self.core.clone();
                    let swipe_feedback = self.transport_feedback.clone();
                    let swipe_take_id = take_id;
                    let segment_crossfade = segment.crossfade_samples;
                    let swipe_button =
                        ButtonView::new(format!("SWIPE #{take_id} {segment_start}..{segment_end}"))
                            .action_id(format!(
                                "comping.swipe.{take_id}.{segment_start}.{segment_end}"
                            ))
                            .tooltip(format!(
                                "Assign take #{take_id} to {segment_start}..{segment_end}"
                            ))
                            .secondary()
                            .disabled(
                                self.arrange_locked.get()
                                    || segment.take_id == take_id
                                    || !range_fits_take,
                            )
                            .on_press(move |_| {
                                if let Some(core) = &swipe_core {
                                    let report = swipe_feedback.clone();
                                    if engine_checked(
                                        commit_comp_swipe(
                                            core,
                                            swipe_take_id,
                                            segment_start,
                                            segment_end,
                                            segment_crossfade,
                                        ),
                                        "Comp swipe",
                                        move |msg| report.set(Some(msg)),
                                    ) {
                                        swipe_feedback.set(Some(format!(
                                            "COMP SWIPE: TAKE #{swipe_take_id} \
                                             {segment_start}..{segment_end}"
                                        )));
                                    }
                                }
                            });
                    comp_rows.push(View::HStack(vec![swipe_button.into()]));
                }
            }
        }
        let comping_card = View::Card(vec![View::VStack(comp_rows)]);

        comping_card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes a minimal mono PCM16 WAV filled with one constant sample.
    fn write_constant_wav(path: &std::path::Path, frames: u32, sample: i16) {
        let mut wav = Vec::with_capacity(44 + frames as usize * 2);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&96_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 2).to_le_bytes());
        for _ in 0..frames {
            wav.extend_from_slice(&sample.to_le_bytes());
        }
        std::fs::write(path, &wav).expect("fixture wav must be writable");
    }

    fn track_region_count(core: &hirari_core_bridge::HirariCore, track_id: u32) -> usize {
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        layout
            .as_array()
            .expect("layout is an array")
            .iter()
            .find(|track| track["id"].as_u64() == Some(u64::from(track_id)))
            .and_then(|track| track["regions"].as_array())
            .map(|regions| regions.len())
            .unwrap_or(0)
    }

    fn comp_segments_of(core: &hirari_core_bridge::HirariCore) -> Vec<CompSegmentRow> {
        parse_comp_segments(&core.comping_snapshot_json())
    }

    fn layout_region_ids(core: &hirari_core_bridge::HirariCore, track_id: u32) -> Vec<u32> {
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        layout
            .as_array()
            .expect("layout is an array")
            .iter()
            .find(|track| track["id"].as_u64() == Some(u64::from(track_id)))
            .and_then(|track| track["regions"].as_array())
            .map(|regions| {
                regions
                    .iter()
                    .filter_map(|region| region["id"].as_u64().map(|id| id as u32))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn region_audio_sample(
        core: &hirari_core_bridge::HirariCore,
        track_id: u32,
        region_id: u32,
        frame: u64,
    ) -> f32 {
        let response = core.ara2_read_region_audio_json(track_id, region_id, frame, 1, 1);
        let value: serde_json::Value = serde_json::from_str(&response).expect("ara2 read response");
        value["samples"][0].as_f64().unwrap_or(f64::NAN) as f32
    }

    /// Seeds two takes over 0..4800 and a two-segment comp via Core APIs,
    /// returning the seeded track id.
    fn seed_comp(core: &hirari_core_bridge::HirariCore, directory: &std::path::Path) -> u32 {
        assert!(
            core.apply_audio_config(48_000, 512),
            "offline engine must accept the fixture sample rate"
        );
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let mut region_ids = Vec::new();
        for (index, sample) in [(1u32, 8192i16), (2u32, -8192i16)] {
            let wav = directory.join(format!("comp-flatten-ui-take-{index}.wav"));
            write_constant_wav(&wav, 4_800, sample);
            assert!(
                core.add_region(track, wav.to_str().expect("wav path"), 0.0),
                "take {index} region import must succeed"
            );
            let known: std::collections::HashSet<u64> =
                region_ids.iter().map(|id| u64::from(*id)).collect();
            let layout: serde_json::Value =
                serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
            let region_id = layout
                .as_array()
                .expect("layout is an array")
                .iter()
                .find(|entry| entry["id"].as_u64() == Some(u64::from(track)))
                .and_then(|entry| entry["regions"].as_array())
                .expect("track regions")
                .iter()
                .filter_map(|region| region["id"].as_u64())
                .find(|id| !known.contains(id))
                .expect("imported region must appear in layout");
            region_ids.push(region_id as u32);
        }
        assert!(core.register_comp_take_with_regions(
            1,
            "UI Flatten Take 1",
            0,
            4_800,
            vec![hirari_core_bridge::comping::TakeRegion {
                track_id: track,
                region_id: region_ids[0],
            }],
        ));
        assert!(core.register_comp_take_with_regions(
            2,
            "UI Flatten Take 2",
            0,
            4_800,
            vec![hirari_core_bridge::comping::TakeRegion {
                track_id: track,
                region_id: region_ids[1],
            }],
        ));
        assert!(core.set_comp_segments(&[(1, 0, 2_400, 0), (2, 2_400, 2_400, 0)]));
        track
    }

    fn fixture_directory(label: &str) -> std::path::PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "hirari-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).expect("fixture directory must be writable");
        directory
    }

    #[test]
    fn flatten_button_renders_comp_region_and_undoes() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let directory = fixture_directory("comp-flatten-ui");
        let track = seed_comp(&core, &directory);
        assert_eq!(track_region_count(&core, track), 2);
        app.workspace_screen.set("AUDIO".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        let button = harness
            .find_button("FLATTEN")
            .expect("flatten button must paint");
        assert!(harness.click_button(button).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("COMP FLATTENED: 4800 frames")
        );
        assert_eq!(
            track_region_count(&core, track),
            3,
            "flatten must add exactly one region"
        );
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        let flattened = layout
            .as_array()
            .expect("layout is an array")
            .iter()
            .find(|entry| entry["id"].as_u64() == Some(u64::from(track)))
            .and_then(|entry| entry["regions"].as_array())
            .expect("track regions")
            .iter()
            .find(|region| region["len"].as_u64() == Some(4_800))
            .expect("flattened region must span the comp");
        assert_eq!(flattened["start"].as_u64(), Some(0));

        core.undo();
        assert_eq!(
            track_region_count(&core, track),
            2,
            "one undo must remove the flattened region"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn flatten_button_without_comp_segments_never_reports_success() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let _core = app.core.clone().expect("headless core must exist");
        app.workspace_screen.set("AUDIO".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        let button = harness
            .find_button("FLATTEN")
            .expect("flatten button must paint");
        let _ = harness.click_button(button);
        let feedback = harness.app().transport_feedback.get();
        assert!(
            !feedback
                .as_deref()
                .is_some_and(|msg| msg.starts_with("COMP FLATTENED")),
            "no-comp flatten must not report success: {feedback:?}"
        );
    }

    #[test]
    fn flatten_button_while_locked_never_reports_success() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let directory = fixture_directory("comp-flatten-ui-locked");
        let track = seed_comp(&core, &directory);
        assert_eq!(track_region_count(&core, track), 2);
        app.workspace_screen.set("AUDIO".to_owned());
        app.show_genesis.set(false);
        app.arrange_locked.set(true);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        let button = harness
            .find_button("FLATTEN")
            .expect("flatten button must paint");
        let _ = harness.click_button(button);
        let feedback = harness.app().transport_feedback.get();
        assert!(
            !feedback
                .as_deref()
                .is_some_and(|msg| msg.starts_with("COMP FLATTENED")),
            "locked flatten must not report success: {feedback:?}"
        );
        assert_eq!(
            track_region_count(&core, track),
            2,
            "locked flatten must not add a region"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn swipe_button_assigns_take_to_segment_range_only_flattens_and_undoes() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let directory = fixture_directory("comp-swipe-ui");
        let track = seed_comp(&core, &directory);
        // Start from take 1 on both segments so the swipe's range is
        // observable: segment 2 (2400..4800) flips to take 2, segment 1
        // must stay on take 1.
        assert!(core.set_comp_segments(&[(1, 0, 2_400, 0), (1, 2_400, 2_400, 0)]));
        let seed_region_ids = layout_region_ids(&core, track);
        // Separate the swipe's comping-history entry from the seeding
        // entries above: comping ops recorded at one native undo depth
        // undo as a single group (back to the group's oldest `before`),
        // so one native edit here gives the swipe its own undo step.
        assert!(core.set_track_name(track, "Swipe Fixture"));
        app.workspace_screen.set("AUDIO".to_owned());
        app.show_genesis.set(false);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1800,
            },
        )
        .unwrap();

        // The real card gesture, through the same `commit_comp_swipe`
        // helper (`swipe_comp_take_region`) the button presses.
        let button = harness
            .find_button("SWIPE #2 2400..4800")
            .expect("swipe button for segment 2 must paint");
        assert!(harness.click_button(button).unwrap());
        assert_eq!(
            harness.app().transport_feedback.get().as_deref(),
            Some("COMP SWIPE: TAKE #2 2400..4800")
        );
        assert_eq!(
            comp_segments_of(&core),
            vec![
                CompSegmentRow {
                    take_id: 1,
                    start: 0,
                    len: 2_400,
                    crossfade_samples: 0,
                },
                CompSegmentRow {
                    take_id: 2,
                    start: 2_400,
                    len: 2_400,
                    crossfade_samples: 0,
                },
            ],
            "swiped range must point at take 2, the range outside unchanged"
        );

        // Flatten (Core-side, as the FLATTEN button does) and check the
        // rendered audio: first half take 1 (+0.25), second half take 2
        // (-0.25) exactly where the swipe landed.
        assert_eq!(core.flatten_comp_to_region(0, None), Some(4_800));
        let flattened_id = layout_region_ids(&core, track)
            .into_iter()
            .find(|id| !seed_region_ids.contains(id))
            .expect("flattened region must be present");
        for (frame, expected) in [(0u64, 0.25f32), (2_400, -0.25), (4_799, -0.25)] {
            let sample = region_audio_sample(&core, track, flattened_id, frame);
            assert!(
                (sample - expected).abs() < 0.01,
                "frame {frame} must render {expected}, got {sample}"
            );
        }

        // Flatten is its own undo transaction; the swipe is the following
        // single comping-history step, so one more undo restores the exact
        // pre-swipe segments.
        core.undo();
        assert_eq!(
            track_region_count(&core, track),
            2,
            "first undo must remove the flattened region"
        );
        core.undo();
        assert_eq!(
            comp_segments_of(&core),
            vec![
                CompSegmentRow {
                    take_id: 1,
                    start: 0,
                    len: 2_400,
                    crossfade_samples: 0,
                },
                CompSegmentRow {
                    take_id: 1,
                    start: 2_400,
                    len: 2_400,
                    crossfade_samples: 0,
                },
            ],
            "one undo past the flatten must restore the pre-swipe segments"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    #[test]
    fn swipe_button_while_locked_never_reports_success() {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let directory = fixture_directory("comp-swipe-ui-locked");
        let _track = seed_comp(&core, &directory);
        assert!(core.set_comp_segments(&[(1, 0, 2_400, 0), (1, 2_400, 2_400, 0)]));
        app.workspace_screen.set("AUDIO".to_owned());
        app.show_genesis.set(false);
        app.arrange_locked.set(true);
        for _ in 0..12 {
            app.poll_engine();
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1800,
            },
        )
        .unwrap();

        let button = harness
            .find_button("SWIPE #2 2400..4800")
            .expect("locked swipe button must still paint (disabled)");
        let _ = harness.click_button(button);
        let feedback = harness.app().transport_feedback.get();
        assert!(
            !feedback
                .as_deref()
                .is_some_and(|msg| msg.starts_with("COMP SWIPE")),
            "locked swipe must not report success: {feedback:?}"
        );
        assert_eq!(
            comp_segments_of(&core),
            vec![
                CompSegmentRow {
                    take_id: 1,
                    start: 0,
                    len: 2_400,
                    crossfade_samples: 0,
                },
                CompSegmentRow {
                    take_id: 1,
                    start: 2_400,
                    len: 2_400,
                    crossfade_samples: 0,
                },
            ],
            "locked swipe must not rewrite any segment"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }
}
