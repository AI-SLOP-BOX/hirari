

/// Parses the engine repeat-section snapshot, dropping invalid
/// rows (non-finite, inverted, or zero-id). Returns None only
/// on a malformed snapshot, like [`try_parse_markers`].
pub fn try_parse_repeat_sections(repeat_json: &str) -> Option<Vec<ArrangeRepeatSection>> {
    #[derive(Deserialize)]
    struct RepeatLayout {
        id: u32,
        start_beat: f64,
        end_beat: f64,
    }
    let sections = serde_json::from_str::<Vec<RepeatLayout>>(repeat_json).ok()?;
    let mut sections = sections
        .into_iter()
        .filter(|section| {
            section.id != 0
                && section.start_beat.is_finite()
                && section.start_beat >= 0.0
                && section.end_beat.is_finite()
                && section.end_beat > section.start_beat
        })
        .map(|section| ArrangeRepeatSection {
            id: section.id,
            start_beat: section.start_beat,
            end_beat: section.end_beat,
        })
        .collect::<Vec<_>>();
    sections.sort_by(|a, b| {
        a.start_beat
            .total_cmp(&b.start_beat)
            .then_with(|| a.end_beat.total_cmp(&b.end_beat))
            .then_with(|| a.id.cmp(&b.id))
    });
    Some(sections)
}

/// One custom drum-lane name override mirrored from the
/// engine (batch 602): the label shown for a drum pitch.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrangeDrumLaneName {
    pub pitch: u8,
    pub name: String,
}

/// Parses the engine drum-lane-name snapshot, dropping
/// invalid rows. Returns None only on a malformed snapshot,
/// like [`try_parse_markers`].
pub fn try_parse_drum_lane_names(lanes_json: &str) -> Option<Vec<ArrangeDrumLaneName>> {
    #[derive(Deserialize)]
    struct LaneLayout {
        pitch: u8,
        name: String,
    }
    let lanes = serde_json::from_str::<Vec<LaneLayout>>(lanes_json).ok()?;
    let mut lanes = lanes
        .into_iter()
        .filter(|lane| !lane.name.trim().is_empty() && lane.name.chars().count() <= 64)
        .map(|lane| ArrangeDrumLaneName {
            pitch: lane.pitch,
            name: lane.name.trim().to_owned(),
        })
        .collect::<Vec<_>>();
    lanes.sort_by_key(|lane| lane.pitch);
    lanes.dedup_by_key(|lane| lane.pitch);
    Some(lanes)
}

pub fn parse_markers(markers_json: &str) -> Vec<ArrangeMarker> {
    try_parse_markers(markers_json).unwrap_or_default()
}

/// Parses the engine groove-template snapshot (`grooves_json()`),
/// dropping invalid rows, mirroring [`try_parse_markers`]; malformed
/// JSON yields `None` so a poll mirror keeps its last good state.
/// Templates come back sorted by id (the engine's storage order) so
/// cyclers walk them deterministically.
pub fn try_parse_grooves(
    grooves_json: &str,
) -> Option<Vec<hirari_core_bridge::project_contracts::GrooveMapContract>> {
    let mut grooves = serde_json::from_str::<
        Vec<hirari_core_bridge::project_contracts::GrooveMapContract>,
    >(grooves_json)
    .ok()?;
    grooves.retain(|groove| groove.id != 0 && groove.validate().is_ok());
    grooves.sort_by_key(|groove| groove.id);
    Some(grooves)
}

/// One persisted arranger section as the UI sees it: beats, not samples.
#[derive(Debug, Clone, PartialEq)]
pub struct ArrangeSection {
    pub id: u32,
    pub name: String,
    pub start_beat: f32,
    pub end_beat: f32,
}

/// Parses the engine arranger-section snapshot into beat-space segments,
/// dropping invalid rows.
pub fn try_parse_arranger_sections(
    sections_json: &str,
    samples_to_beats: impl Fn(u64) -> f64,
) -> Option<Vec<ArrangeSection>> {
    #[derive(Deserialize)]
    struct SectionLayout {
        id: u32,
        name: String,
        start_sample: u64,
        end_sample: u64,
    }
    let sections = serde_json::from_str::<Vec<SectionLayout>>(sections_json).ok()?;
    Some(
        sections
            .into_iter()
            .filter(|section| section.id != 0 && section.end_sample > section.start_sample)
            .map(|section| {
                let start_beat = samples_to_beats(section.start_sample);
                let end_beat = samples_to_beats(section.end_sample);
                ArrangeSection {
                    id: section.id,
                    name: section.name,
                    start_beat: start_beat.max(0.0) as f32,
                    end_beat: end_beat.max(0.0) as f32,
                }
            })
            .collect(),
    )
}

pub fn parse_arranger_sections(
    sections_json: &str,
    samples_to_beats: impl Fn(u64) -> f64,
) -> Vec<ArrangeSection> {
    try_parse_arranger_sections(sections_json, samples_to_beats).unwrap_or_default()
}

/// The furthest clip end across all lanes, used to size the timeline.
pub fn last_clip_end(tracks: &[ArrangeTrack]) -> f32 {
    tracks
        .iter()
        .flat_map(|track| track.clips.iter())
        .map(|clip| clip.start_beat + clip.length_beats.max(0.0))
        .filter(|end| end.is_finite())
        .fold(0.0f32, f32::max)
}

/// Zoom limits, matching the toolbar buttons (×/÷1.25 per step).
/// Fit-to-width is zoom 1.0; zooming out past fit would only leave empty
/// space, so the floor is 1.0 rather than 0.25.
pub const ARRANGE_ZOOM_MIN: f32 = 1.0;
pub const ARRANGE_ZOOM_MAX: f32 = 8.0;

/// Pixel layout of one arrangement canvas. Zoom 1.0 fits the whole

#[path = "../arrange_canvas_model.rs"]
mod canvas_model;
pub use canvas_model::*;

#[cfg(test)]
mod comp_lane_tests {
    use super::*;

    fn fixture_snapshot() -> &'static str {
        r#"{"takes":[
            {"id":1,"name":"A","start_sample":0,"end_sample":4800,"regions":[{"track_id":7,"region_id":11}]},
            {"id":2,"name":"B","start_sample":0,"end_sample":4800,"regions":[{"track_id":7,"region_id":12}]}
        ],"current_comp":[
            {"take_id":1,"start":0,"len":2400,"crossfade_samples":120},
            {"take_id":1,"start":2400,"len":2400,"crossfade_samples":240}
        ]}"#
    }

    #[test]
    fn comping_snapshot_distributes_segments_and_regions_onto_takes() {
        let takes = try_parse_comping_takes(fixture_snapshot()).expect("fixture parses");
        assert_eq!(takes.len(), 2);
        assert_eq!(
            takes[0].regions,
            vec![CompTakeRegion {
                track_id: 7,
                region_id: 11
            }]
        );
        assert_eq!(
            takes[0].segments,
            vec![
                CompSegment {
                    take_id: 1,
                    start: 0,
                    len: 2400,
                    crossfade_samples: 120
                },
                CompSegment {
                    take_id: 1,
                    start: 2400,
                    len: 2400,
                    crossfade_samples: 240
                },
            ]
        );
        assert!(takes[1].segments.is_empty());
        // The raw segment list keeps every boundary for click ranges.
        assert_eq!(parse_comping_segments(fixture_snapshot()).len(), 2);
        assert!(parse_comping_segments("not json").is_empty());
    }

    #[test]
    fn attach_comp_takes_links_by_region_and_resets_stale_rows() {
        let takes = try_parse_comping_takes(fixture_snapshot()).expect("fixture parses");
        let clip = |id: i32, start_beat: f32| ArrangeClip {
            id,
            name: String::new(),
            start_beat,
            length_beats: 4.0,
            midi: false,
            midi_onsets: None,
            sync_group: 0,
            trim_start: 0.0,
            trim_end: 1.0,
            reverse: false,
            fade_in: 0.0,
            fade_out: 0.0,
            fade_in_shape: 0,
            fade_out_shape: 0,
            warp_ratio: 1.0,
            pitch_preserve_warp: false,
            gain: 1.0,
            pitch_semitones: 0.0,
            loop_count: 1,
            muted: false,
            locked: false,
            warp_markers: Vec::new(),
            source_length: 0,
            hitpoints: Vec::new(),
            source_offset: 0,
            source_sample_rate: 0.0,
            comp_takes: vec![takes[0].clone()],
        };
        let mut tracks = vec![ArrangeTrack {
            id: 7,
            name: "Vox".into(),
            kind: "Audio".into(),
            color: track_color(0),
            clips: vec![clip(11, 0.0), clip(99, 8.0)],
            volume: 1.0,
            pan: 0.0,
            muted: false,
            solo: false,
            record_armed: false,
            phase_inverted: false,
            delay_samples: 0,
            expression_map: Vec::new(),
            plugin_types: Vec::new(),
            plugin_bypass: Vec::new(),
            volume_automation: Vec::new(),
            pan_automation: Vec::new(),
            plugin_automation: Vec::new(),
            visual_color: None,
            hidden: false,
            stack_collapsed: false,
        }];
        attach_comp_takes(&mut tracks, &takes);
        let first = &tracks[0].clips[0];
        // Take 1's region 11 is this clip; take 2's region 12 has no
        // parsed clip here, so only take 1 (with its segments) attaches.
        assert_eq!(first.comp_takes.len(), 1);
        assert_eq!(first.comp_takes[0].id, 1);
        assert_eq!(first.comp_takes[0].segments.len(), 2);
        // The far clip overlaps no take region: stale preset row cleared.
        assert!(tracks[0].clips[1].comp_takes.is_empty());
        // Re-attaching an empty snapshot clears everything.
        attach_comp_takes(&mut tracks, &[]);
        assert!(tracks[0].clips[0].comp_takes.is_empty());
    }

    #[test]
    fn attach_comp_takes_links_lane_takes_to_midi_clips_by_track_and_span() {
        // Batch 422: lane takes (region_id == 0) attach to MIDI span
        // clips on their track when beat spans overlap; audio takes
        // never attach to MIDI clips and lane takes never attach to
        // audio clips.
        let lane_take = |id: u32, track_id: u32, start_beat: f32, end_beat: f32| CompTake {
            id,
            name: format!("MIDI Pass {id}"),
            start_sample: 0,
            end_sample: 0,
            regions: vec![CompTakeRegion {
                track_id,
                region_id: 0,
            }],
            lane: true,
            start_beat,
            end_beat,
            segments: Vec::new(),
        };
        let audio_take = CompTake {
            id: 9,
            name: "Audio Take".into(),
            start_sample: 0,
            end_sample: 0,
            regions: vec![CompTakeRegion {
                track_id: 7,
                region_id: 11,
            }],
            lane: false,
            start_beat: 0.0,
            end_beat: 4.0,
            segments: Vec::new(),
        };
        let clip = |id: i32, midi: bool, start_beat: f32| ArrangeClip {
            id,
            name: String::new(),
            start_beat,
            length_beats: 4.0,
            midi,
            midi_onsets: None,
            sync_group: 0,
            trim_start: 0.0,
            trim_end: 1.0,
            reverse: false,
            fade_in: 0.0,
            fade_out: 0.0,
            fade_in_shape: 0,
            fade_out_shape: 0,
            warp_ratio: 1.0,
            pitch_preserve_warp: false,
            gain: 1.0,
            pitch_semitones: 0.0,
            loop_count: 1,
            muted: false,
            locked: false,
            warp_markers: Vec::new(),
            source_length: 0,
            hitpoints: Vec::new(),
            source_offset: 0,
            source_sample_rate: 0.0,
            comp_takes: Vec::new(),
        };
        let mut tracks = vec![ArrangeTrack {
            id: 7,
            name: "Keys".into(),
            kind: "Midi".into(),
            color: track_color(0),
            clips: vec![
                clip(-1, true, 0.0),
                clip(11, false, 0.0),
                clip(-2, true, 16.0),
            ],
            volume: 1.0,
            pan: 0.0,
            muted: false,
            solo: false,
            record_armed: false,
            phase_inverted: false,
            delay_samples: 0,
            expression_map: Vec::new(),
            plugin_types: Vec::new(),
            plugin_bypass: Vec::new(),
            volume_automation: Vec::new(),
            pan_automation: Vec::new(),
            plugin_automation: Vec::new(),
            visual_color: None,
            hidden: false,
            stack_collapsed: false,
        }];
        let takes = vec![
            lane_take(1, 7, 0.0, 4.0),
            lane_take(2, 7, 8.0, 12.0),
            lane_take(3, 9, 0.0, 4.0),
            audio_take,
        ];
        attach_comp_takes(&mut tracks, &takes);
        let midi_clip = &tracks[0].clips[0];
        assert_eq!(
            midi_clip
                .comp_takes
                .iter()
                .map(|take| take.id)
                .collect::<Vec<_>>(),
            vec![1],
            "only the overlapping same-track lane take attaches to the MIDI span"
        );
        let audio_clip = &tracks[0].clips[1];
        assert_eq!(
            audio_clip
                .comp_takes
                .iter()
                .map(|take| take.id)
                .collect::<Vec<_>>(),
            vec![9],
            "audio clip keeps only its region-linked audio take"
        );
        assert!(
            tracks[0].clips[2].comp_takes.is_empty(),
            "non-overlapping MIDI span attaches nothing"
        );
    }

    #[test]
    fn comp_lane_drag_and_click_ranges_clamp_and_expand() {
        let to_samples = |beat: f64| (beat * 2400.0) as u64;
        let segments = vec![
            CompSegment {
                take_id: 1,
                start: 0,
                len: 2400,
                crossfade_samples: 120,
            },
            CompSegment {
                take_id: 1,
                start: 2400,
                len: 2400,
                crossfade_samples: 240,
            },
        ];
        // Right-to-left drag sorts the ends (1 beat..2 beats).
        assert_eq!(
            comp_drag_range(2.0, 1.0, 0, 4800, to_samples),
            Some((2400, 4800))
        );
        // Drag ends clamp into the take span.
        assert_eq!(
            comp_drag_range(0.5, 9.0, 1200, 3600, to_samples),
            Some((1200, 3600))
        );
        // Zero-length drag has no range (the canvas treats it as a click).
        assert_eq!(comp_drag_range(1.0, 1.0, 0, 4800, to_samples), None);
        // Click mid-segment assigns press..next boundary, card parity.
        assert_eq!(
            comp_click_range(0.25, &segments, 0, 4800, to_samples),
            Some((600, 2400))
        );
        assert_eq!(
            comp_click_range(1.5, &segments, 0, 4800, to_samples),
            Some((3600, 4800))
        );
        // Click at the comp end has no following boundary.
        assert_eq!(comp_click_range(2.0, &segments, 0, 4800, to_samples), None);
        // Crossfade comes from the segment containing the range start,
        // capped to the range length the core will accept.
        assert_eq!(comp_crossfade_for_range(&segments, 2500, 4800), 240);
        assert_eq!(comp_crossfade_for_range(&segments, 100, 200), 100);
        assert_eq!(comp_crossfade_for_range(&segments, 4800, 4800), 0);
        // Already-owned ranges are no-ops, partial ranges are not.
        assert!(comp_range_fully_owned(&segments, 1, 0, 4800));
        assert!(comp_range_fully_owned(&segments, 1, 100, 200));
        assert!(!comp_range_fully_owned(&segments, 2, 0, 4800));
        assert!(comp_range_fully_owned(&segments, 1, 2000, 2600));
    }

    #[test]
    fn comp_take_rows_partition_the_clip_body_and_gate_short_rows() {
        // One 376px lane: the clip body caps at 42px, so two takes get
        // 21px rows and a press lands on exactly one of them.
        let geometry = arrange_canvas_geometry(1100.0, 400.0, 128.0, 1, 1.0, 0.0);
        let (lane_top, lane_height) = geometry.clip_lane(0, false, false);
        let rows = geometry.comp_take_rows(lane_top, lane_height, 2);
        assert_eq!(rows.len(), 2);
        assert!((rows[0].1 - 21.0).abs() < 0.01);
        assert!((rows[1].0 - (rows[0].0 + rows[0].1)).abs() < 0.01);
        let y0 = rows[0].0 + rows[0].1 / 2.0;
        let y1 = rows[1].0 + rows[1].1 / 2.0;
        assert_eq!(geometry.comp_take_at(lane_top, lane_height, 2, y0), Some(0));
        assert_eq!(geometry.comp_take_at(lane_top, lane_height, 2, y1), Some(1));
        assert_eq!(
            geometry.comp_take_at(lane_top, lane_height, 2, lane_top),
            None
        );
        // A 16px body split three ways drops below the 8px hit-test floor.
        assert_eq!(
            geometry.comp_take_at(lane_top, 20.0, 3, lane_top + 8.0),
            None
        );
        assert_eq!(geometry.comp_take_at(lane_top, lane_height, 0, y0), None);
    }
}

#[cfg(test)]
mod track_visuals_parse_tests {
    use super::*;

    #[test]
    fn try_parse_track_visuals_distinguishes_failure_from_empty() {
        assert!(try_parse_track_visuals("not json").is_none());
        assert!(try_parse_track_visuals("[]").is_some_and(|rows| rows.is_empty()));
        let rows = try_parse_track_visuals(r#"[{"track_id":2,"hidden":true}]"#)
            .expect("fixture must parse");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].track_id, 2);
        assert!(rows[0].hidden);
        // The legacy wrapper keeps its unwrap-to-empty contract.
        assert!(parse_track_visuals("not json").is_empty());
    }
}
