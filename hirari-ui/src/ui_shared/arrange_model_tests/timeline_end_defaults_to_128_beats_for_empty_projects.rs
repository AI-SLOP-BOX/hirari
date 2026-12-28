
use super::*;

#[test]
fn timeline_end_defaults_to_128_beats_for_empty_projects() {
    assert_eq!(arrangement_timeline_end(0.0, &[]), 128.0);
}

#[test]
fn timeline_end_rounds_up_to_a_bar_boundary() {
    // 4/4: a clip ending mid-bar 5 (beat 18) rounds to beat 20, but the
    // 128-beat floor still dominates a short project.
    assert_eq!(arrangement_timeline_end(18.0, &[]), 128.0);
    // A long project ending at beat 130 rounds up to the next bar (132).
    assert_eq!(arrangement_timeline_end(130.0, &[]), 132.0);
}

#[test]
fn timeline_end_respects_a_meter_change() {
    // 3/4 from beat 0 means 3-beat bars; 130 rounds to 132.
    let meters = valid_time_signatures(&[0.0, 3.0, 4.0]);
    assert_eq!(arrangement_timeline_end(130.0, &meters), 132.0);
}

#[test]
fn timeline_end_snaps_to_a_meter_change_after_the_clip() {
    // 4/4 then 3/4 at beat 18; a clip ending at 17 rounds to the change.
    let meters = valid_time_signatures(&[0.0, 4.0, 4.0, 18.0, 3.0, 4.0]);
    assert_eq!(arrangement_timeline_end(17.0, &meters), 128.0);
    // Past the 128-beat floor the same snap lands on the change itself.
    let meters = valid_time_signatures(&[0.0, 4.0, 4.0, 130.0, 3.0, 4.0]);
    assert_eq!(arrangement_timeline_end(129.0, &meters), 130.0);
}

#[test]
fn timeline_end_snaps_to_a_meter_change_inside_the_bar() {
    // 2/4 at beat 6 interrupts the 4/4 bar 4..8; a clip ending at 5
    // rounds to the interrupting change at 6.
    let meters = valid_time_signatures(&[0.0, 4.0, 4.0, 6.0, 2.0, 4.0]);
    assert_eq!(arrangement_timeline_end(5.0, &meters), 128.0);
    let meters = valid_time_signatures(&[0.0, 4.0, 4.0, 134.0, 2.0, 4.0]);
    assert_eq!(arrangement_timeline_end(133.0, &meters), 134.0);
}

#[test]
fn measure_starts_count_four_four_bars() {
    // A measure starting exactly at `end_beat` is past the timeline, so
    // the starts run through the bar before it.
    let starts = arrangement_measure_starts(&[], 16.0);
    let beats = starts.iter().map(|m| m.beat).collect::<Vec<_>>();
    assert_eq!(beats, vec![0.0, 4.0, 8.0, 12.0]);
    assert_eq!(starts.last().unwrap().number, 4);
}

#[test]
fn measure_starts_follow_a_meter_change() {
    // 4/4 then 3/4 at beat 8: bars at 0,4,8,11,14.
    let starts = arrangement_measure_starts(&[0.0, 4.0, 4.0, 8.0, 3.0, 4.0], 16.0);
    let beats = starts.iter().map(|m| m.beat).collect::<Vec<_>>();
    assert_eq!(beats, vec![0.0, 4.0, 8.0, 11.0, 14.0]);
}

#[test]
fn invalid_time_signatures_are_dropped() {
    // Denominator 3 is not a power of two, so the middle event drops;
    // 5/4 is a valid meter and is kept.
    let meters = valid_time_signatures(&[0.0, 4.0, 4.0, 4.0, 4.0, 3.0, 8.0, 3.0, 4.0]);
    assert_eq!(meters, vec![(0.0, 4, 4), (8.0, 3, 4)]);
    let meters = valid_time_signatures(&[0.0, 5.0, 4.0]);
    assert_eq!(meters, vec![(0.0, 5, 4)]);
}

#[test]
fn midi_spans_group_by_contiguity() {
    // Three adjacent notes then an isolated note five beats later.
    let groups = group_midi_spans(vec![(0.0, 1.0), (1.0, 2.0), (2.0, 3.0), (8.0, 9.0)]);
    assert_eq!(groups, vec![(0.0, 3.0), (8.0, 9.0)]);
}

#[test]
fn midi_spans_sort_unordered_input() {
    let groups = group_midi_spans(vec![(8.0, 9.0), (0.0, 1.0), (1.0, 2.0)]);
    assert_eq!(groups, vec![(0.0, 2.0), (8.0, 9.0)]);
}

#[test]
fn midi_pitch_labels_cover_the_full_range_without_underflow() {
    assert_eq!(midi_pitch_label(0), "C-1");
    assert_eq!(midi_pitch_label(60), "C4");
    assert_eq!(midi_pitch_label(127), "G9");
    assert_eq!(midi_pitch_label(255), "G9");
}

#[test]
fn parses_tracks_and_regions_from_layout_json() {
    let json = r#"[{"id":7,"name":"Drums","type":"Audio","volume":0.5,"pan":-0.25,"mute":true,"solo":true,"record_armed":true,"phase_invert":true,"track_delay_samples":4800,"expression_map":[{"articulation_id":1,"name":"Short","keyswitch_pitch":36}],"plugin_types":[0,7],"plugin_bypass":[false,true],"regions":[
            {"id":1,"name":"Kick","start":0,"len":48000,"sync_group":3,"fade_in_samples":12000,"fade_out_samples":6000,"clip_gain":1.5},
            {"id":2,"name":"Snare","start":96000,"len":48000,"reverse":true}]}]"#;
    // 48000 samples == 1 beat in this fixture's conversion.
    let tracks = parse_arrange_tracks(json, |samples| samples as f64 / 48000.0);
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].id, 7);
    assert_eq!(tracks[0].kind, "Audio");
    assert_eq!(tracks[0].clips.len(), 2);
    assert_eq!(tracks[0].clips[0].start_beat, 0.0);
    assert_eq!(tracks[0].clips[0].length_beats, 1.0);
    assert_eq!(tracks[0].clips[1].start_beat, 2.0);
    assert!(!tracks[0].clips[0].midi);
    assert_eq!(tracks[0].clips[0].sync_group, 3);
    assert_eq!(tracks[0].clips[1].sync_group, 0);
    assert!(!tracks[0].clips[0].reverse);
    assert!(tracks[0].clips[1].reverse);
    assert_eq!(tracks[0].clips[0].fade_in, 0.25);
    assert_eq!(tracks[0].clips[0].fade_out, 0.125);
    assert_eq!(tracks[0].clips[0].gain, 1.5);
    assert_eq!(tracks[0].volume, 0.5);
    assert_eq!(tracks[0].pan, -0.25);
    assert!(tracks[0].muted);
    assert!(tracks[0].solo);
    assert!(tracks[0].record_armed);
    assert!(tracks[0].phase_inverted);
    assert_eq!(tracks[0].delay_samples, 4800);
    assert_eq!(tracks[0].expression_map.len(), 1);
    assert_eq!(tracks[0].expression_map[0].keyswitch_pitch, Some(36));
    assert_eq!(tracks[0].plugin_types, vec![0, 7]);
    assert_eq!(tracks[0].plugin_bypass, vec![false, true]);
    // No base_length published: full-clip trim window.
    assert_eq!(tracks[0].clips[0].trim_start, 0.0);
    assert_eq!(tracks[0].clips[0].trim_end, 1.0);
}

#[test]
fn malformed_layout_json_yields_no_tracks() {
    assert!(parse_arrange_tracks("not json", |_| 0.0).is_empty());
    assert!(parse_arrange_tracks("[]", |_| 0.0).is_empty());
}

#[test]
fn visible_arrange_lanes_match_clip_hit_tests() {
    let json = r#"[
        {"id":1,"name":"Lead","type":"MIDI","volume":1.0,"pan":0.0,"mute":false,
         "regions":[{"id":11,"name":"Lead notes","start":0,"len":192000}]},
        {"id":2,"name":"Bus","type":"Bus","volume":1.0,"pan":0.0,"mute":false,
         "regions":[{"id":21,"name":"Bus region","start":0,"len":192000}]},
        {"id":3,"name":"Chords","type":"MIDI","volume":1.0,"pan":0.0,"mute":false,
         "regions":[{"id":31,"name":"Chord notes","start":0,"len":192000}]},
        {"id":4,"name":"Room Verb","type":" Aux ","volume":1.0,"pan":0.0,"mute":false,
         "regions":[{"id":41,"name":"Return","start":0,"len":192000}]}
    ]"#;
    let tracks = visible_arrange_tracks(parse_arrange_tracks(json, |samples| {
        samples as f64 / 48000.0
    }));
    assert_eq!(
        tracks.iter().map(|track| track.id).collect::<Vec<_>>(),
        vec![1, 3]
    );
    let geometry = arrange_canvas_geometry(640.0, 224.0, 128.0, tracks.len(), 1.0, 0.0);
    assert_eq!(clip_at(&tracks, &geometry, 141.90625, 74.0), Some((1, 11)));
    // Lane 1 is Chords, not the hidden Bus between Lead and Chords.
    assert_eq!(clip_at(&tracks, &geometry, 141.90625, 174.0), Some((3, 31)));
}

#[test]
fn track_visuals_attach_color_and_hidden_with_palette_fallback() {
    let json = r#"[
        {"id":1,"name":"Lead","type":"MIDI","volume":1.0,"pan":0.0,"mute":false,"regions":[]},
        {"id":2,"name":"Bass","type":"Audio","volume":1.0,"pan":0.0,"mute":false,"regions":[]},
        {"id":3,"name":"Bus","type":"Bus","volume":1.0,"pan":0.0,"mute":false,"regions":[]}
    ]"#;
    let mut tracks = parse_arrange_tracks(json, |samples| samples as f64 / 48000.0);
    // No mirror rows: palette-by-index fallback, nothing hidden.
    assert_eq!(tracks[0].visual_color, None);
    assert_eq!(tracks[0].color, track_color(0));
    assert_eq!(tracks[0].effective_color(), track_color(0));
    assert!(!tracks[0].hidden);

    let visuals = parse_track_visuals(
        r#"[{"track_id":1,"color":3368652,"hidden":true},{"track_id":2,"hidden":true}]"#,
    );
    attach_track_visuals(&mut tracks, &visuals);
    // 3368652 = 0x3366CC.
    assert_eq!(tracks[0].visual_color, Some([0x33, 0x66, 0xCC]));
    assert_eq!(tracks[0].color, [0x33, 0x66, 0xCC]);
    assert_eq!(tracks[0].effective_color(), [0x33, 0x66, 0xCC]);
    assert!(tracks[0].hidden);
    // A hidden-only row leaves the palette color in place.
    assert_eq!(tracks[1].visual_color, None);
    assert_eq!(tracks[1].effective_color(), track_color(1));
    assert!(tracks[1].hidden);

    // Malformed mirror JSON parses to no rows rather than panicking.
    assert!(parse_track_visuals("nope").is_empty());
}

#[test]
fn visible_arrange_tracks_excludes_hidden_but_mirror_keeps_them() {
    let json = r#"[
        {"id":1,"name":"Lead","type":"MIDI","volume":1.0,"pan":0.0,"mute":false,"regions":[]},
        {"id":2,"name":"Bass","type":"Audio","volume":1.0,"pan":0.0,"mute":false,"regions":[]},
        {"id":3,"name":"Bus","type":"Bus","volume":1.0,"pan":0.0,"mute":false,"regions":[]}
    ]"#;
    let mut tracks = parse_arrange_tracks(json, |samples| samples as f64 / 48000.0);
    let visuals = parse_track_visuals(r#"[{"track_id":2,"hidden":true}]"#);
    attach_track_visuals(&mut tracks, &visuals);
    // The full snapshot (mixer/track lists) still carries the hidden
    // track and the bus; only the arrange lanes drop them.
    assert!(tracks.iter().any(|track| track.id == 2 && track.hidden));
    assert_eq!(tracks.len(), 3);
    let visible = visible_arrange_tracks(tracks);
    assert_eq!(
        visible.iter().map(|track| track.id).collect::<Vec<_>>(),
        vec![1]
    );
}

#[test]
fn collapsed_track_stack_hides_member_lanes_and_expanding_restores_them() {
    let json = r#"[
        {"id":1,"name":"Lead","type":"MIDI","volume":1.0,"pan":0.0,"mute":false,"regions":[]},
        {"id":2,"name":"Bass","type":"Audio","volume":1.0,"pan":0.0,"mute":false,"regions":[]},
        {"id":3,"name":"Vocal","type":"Audio","volume":1.0,"pan":0.0,"mute":false,"regions":[]}
    ]"#;
    let mut tracks = parse_arrange_tracks(json, |samples| samples as f64 / 48000.0);
    let collapsed = parse_track_stacks(
        r#"[{"id":1,"name":"Folder","member_track_ids":[1,2],"master_gain":1.0,"collapsed":true}]"#,
    );
    attach_track_stack_collapse(&mut tracks, &collapsed);
    // The full snapshot (mixer/track lists) keeps every member; only the
    // arrange lanes drop the collapsed stack's members.
    assert_eq!(tracks.len(), 3);
    assert!(tracks
        .iter()
        .any(|track| track.id == 1 && track.stack_collapsed));
    assert!(tracks
        .iter()
        .any(|track| track.id == 2 && track.stack_collapsed));
    assert!(tracks
        .iter()
        .any(|track| track.id == 3 && !track.stack_collapsed));
    let visible = visible_arrange_tracks(tracks.clone());
    assert_eq!(
        visible.iter().map(|track| track.id).collect::<Vec<_>>(),
        vec![3]
    );
    // Expanding the stack clears every member's collapse flag.
    let expanded = parse_track_stacks(
        r#"[{"id":1,"name":"Folder","member_track_ids":[1,2],"master_gain":1.0,"collapsed":false}]"#,
    );
    attach_track_stack_collapse(&mut tracks, &expanded);
    assert!(tracks.iter().all(|track| !track.stack_collapsed));
    let visible = visible_arrange_tracks(tracks);
    assert_eq!(
        visible.iter().map(|track| track.id).collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
}

#[test]
fn track_color_palette_packs_to_rgb() {
    assert_eq!(TRACK_COLOR_PALETTE.len(), 8);
    for (_label, packed) in TRACK_COLOR_PALETTE {
        assert!(packed <= 0x00FF_FFFF);
        assert_eq!(packed_track_color_of(packed_track_color(packed)), packed);
    }
    assert_eq!(packed_track_color(0x3366CC), [0x33, 0x66, 0xCC]);
}

#[test]
fn markers_parse_sorted_and_drop_invalid() {
    let json = r##"[{"id":2,"label":"B","beat":8.0,"color":"#ff0000"},{"id":0,"label":"bad","beat":1.0},
            {"id":1,"label":"A","beat":4.0,"color":"not-a-color"}]"##;
    let markers = parse_markers(json);
    assert_eq!(markers.len(), 2);
    assert_eq!(markers[0].id, 1);
    assert_eq!(markers[1].beat, 8.0);
    assert_eq!(markers[1].color, [255, 0, 0]);
    // Unparseable and missing colors take the sync default.
    assert_eq!(markers[0].color, [0x64, 0x72, 0xa8]);
    let markers = parse_markers(r#"[{"id":3,"label":"C","beat":2.0}]"#);
    assert_eq!(markers[0].color, [0x64, 0x72, 0xa8]);
    // A valid end_beat is preserved; an invalid one (<= beat) degrades to
    // a point marker without dropping the row.
    let markers = parse_markers(
        r#"[{"id":4,"label":"D","beat":2.0,"end_beat":6.0},{"id":5,"label":"E","beat":4.0,"end_beat":4.0},{"id":6,"label":"F","beat":8.0}]"#,
    );
    assert_eq!(markers.len(), 3);
    assert_eq!(markers[0].end_beat, Some(6.0));
    assert_eq!(markers[1].end_beat, None);
    assert_eq!(markers[2].end_beat, None);
}

#[test]
fn canvas_geometry_fits_timeline_to_width() {
    // 128 beats across the 506px after the responsive 134px header is
    // 3.953125 px/beat; two lanes split the area below the 24px ruler.
    let geometry = arrange_canvas_geometry(640.0, 224.0, 128.0, 2, 1.0, 0.0);
    assert_eq!(geometry.header_width, 134.0);
    assert_eq!(geometry.px_per_beat, 3.953125);
    assert_eq!(geometry.ruler_height, 24.0);
    assert_eq!(geometry.lane_height, 100.0);
    assert_eq!(geometry.x_for_beat(10.0), 173.53125);
    assert_eq!(geometry.x_for_beat(-1.0), 130.046875);
    assert_eq!(geometry.beat_for_x(173.53125), 10.0);
    assert_eq!(geometry.beat_for_x(-5.0), 0.0);
    assert_eq!(
        arrange_canvas_geometry(0.0, 0.0, 128.0, 0, 1.0, 0.0).beat_for_x(50.0),
        0.0
    );
    assert_eq!(geometry.y_for_lane(1), 124.0);
}

#[test]
fn canvas_geometry_handles_degenerate_sizes() {
    let geometry = arrange_canvas_geometry(0.0, 0.0, 128.0, 0, 1.0, 0.0);
    assert_eq!(geometry.px_per_beat, 0.0);
    assert_eq!(geometry.lane_height, 0.0);
    assert!(geometry.beat_step.is_finite());
    let geometry = arrange_canvas_geometry(f32::NAN, f32::INFINITY, f32::NAN, 3, 1.0, 0.0);
    assert_eq!(geometry.px_per_beat, 0.0);
    assert_eq!(geometry.lane_height, 0.0);
}

#[test]
fn canvas_grid_step_adapts_to_zoom() {
    // At 20 px/beat the grid draws every beat; zoomed far out (below
    // 4 px/beat) it steps by whole beats only when lines would merge.
    assert_eq!(
        arrange_canvas_geometry(2560.0, 100.0, 128.0, 1, 1.0, 0.0).beat_step,
        1.0
    );
    // 128 beats in the 142px timeline after the 90px minimum header is
    // 1 px/beat, so the step is 4 beats.
    assert_eq!(
        arrange_canvas_geometry(232.0, 100.0, 128.0, 1, 1.0, 0.0).beat_step,
        4.0
    );
}

#[test]
fn canvas_zoom_scales_and_scroll_shifts() {
    // Fit is 3.953125 px/beat; zoom 2 doubles it and scroll 10 moves
    // the window so beat 10 sits at the header edge and beat 20 at
    // header + 79.0625.
    let geometry = arrange_canvas_geometry(640.0, 224.0, 128.0, 2, 2.0, 10.0);
    assert_eq!(geometry.px_per_beat, 7.90625);
    assert_eq!(geometry.scroll_beats, 10.0);
    assert_eq!(geometry.x_for_beat(10.0), 134.0);
    assert_eq!(geometry.x_for_beat(20.0), 213.0625);
    assert_eq!(geometry.beat_for_x(213.0625), 20.0);
}

#[test]
fn canvas_zoom_and_scroll_are_clamped() {
    // Zoom clamps to [1, 8]; at zoom 8 the 506px timeline shows 16
    // beats, so scroll clamps to 128 - 16 = 112.
    let geometry = arrange_canvas_geometry(640.0, 224.0, 128.0, 2, 100.0, 999.0);
    assert_eq!(geometry.px_per_beat, 31.625);
    assert_eq!(geometry.scroll_beats, 112.0);
    let geometry = arrange_canvas_geometry(640.0, 224.0, 128.0, 2, 0.1, -5.0);
    assert_eq!(geometry.px_per_beat, 3.953125);
    assert_eq!(geometry.scroll_beats, 0.0);
    // At fit zoom there is nothing to scroll.
    let geometry = arrange_canvas_geometry(640.0, 224.0, 128.0, 2, 1.0, 50.0);
    assert_eq!(geometry.scroll_beats, 0.0);
}

#[test]
fn region_mute_parses_from_the_layout_json() {
    // The engine publishes per-region "muted" in the layout JSON and the
    // arrange model must round-trip it so the mute tool and the ghost
    // paint agree with what the audio path will do.
    let json = r#"[{"id":7,"name":"A","type":"Audio","volume":1.0,"pan":0.0,"mute":false,
        "regions":[{"id":3,"name":"Take","start":256,"len":2048,"muted":true},
                   {"id":4,"name":"Live","start":4096,"len":2048}]}]"#;
    let tracks = parse_arrange_tracks(json, |samples| samples as f64 / 512.0);
    assert_eq!(tracks.len(), 1);
    let clips = &tracks[0].clips;
    assert_eq!(clips.len(), 2);
    assert!(clips[0].muted, "engine-declared mute must reach the clip");
    assert!(!clips[1].muted, "default parse stays unmuted");
}

#[test]
fn clip_at_finds_clip_under_point() {
    let tracks = vec![ArrangeTrack {
        id: 7,
        name: "A".into(),
        kind: "Audio".into(),
        color: [0, 0, 0],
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
        clips: vec![
            ArrangeClip {
                id: 1,
                name: "a".into(),
                start_beat: 0.0,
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
                pitch_semitones: 0.0,
                warp_ratio: 1.0,
                pitch_preserve_warp: false,

                loop_count: 1,
                muted: false,
                locked: false,
                warp_markers: Vec::new(),
                source_length: 0,
                hitpoints: Vec::new(),
                source_offset: 0,
                source_sample_rate: 0.0,
                comp_takes: Vec::new(),

                gain: 1.0,
            },
            ArrangeClip {
                id: 2,
                name: "b".into(),
                start_beat: 8.0,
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
                pitch_semitones: 0.0,
                warp_ratio: 1.0,
                pitch_preserve_warp: false,

                loop_count: 1,
                muted: false,
                locked: false,
                warp_markers: Vec::new(),
                source_length: 0,
                hitpoints: Vec::new(),
                source_offset: 0,
                source_sample_rate: 0.0,
                comp_takes: Vec::new(),

                gain: 1.0,
            },
        ],
    }];
    // 506px / 128 beats = 3.953125 px/beat after the 134px header,
    // ruler 24, lane 100. Beat 2 is at x=141.90625, beat 9 at 169.578125.
    let geometry = arrange_canvas_geometry(640.0, 124.0, 128.0, 1, 1.0, 0.0);
    assert_eq!(clip_at(&tracks, &geometry, 141.90625, 50.0), Some((7, 1)));
    assert_eq!(clip_at(&tracks, &geometry, 169.578125, 50.0), Some((7, 2)));
    // Empty lane space, ruler band and below the lane miss. Beat 6
    // (x=157.71875) is the gap between the clips.
    assert_eq!(clip_at(&tracks, &geometry, 157.71875, 50.0), None);
    assert_eq!(clip_at(&tracks, &geometry, 10.0, 10.0), None);
    assert_eq!(clip_at(&tracks, &geometry, 10.0, 200.0), None);
    assert_eq!(clip_at(&tracks, &geometry, 133.0, 50.0), None);
    assert_eq!(clip_at(&tracks, &geometry, f32::NAN, 50.0), None);
    assert_eq!(clip_at(&tracks, &geometry, 141.90625, f32::INFINITY), None);
    // Zoom 2 (7.90625 px/beat) scrolled 8: clip b (8..12) starts at
    // the header edge; beat 8.5 is at x=138.953125.
    let geometry = arrange_canvas_geometry(640.0, 124.0, 128.0, 1, 2.0, 8.0);
    assert_eq!(clip_at(&tracks, &geometry, 138.953125, 50.0), Some((7, 2)));
}

#[test]
fn parses_trim_window_from_layout() {
    // Halfway through a 96000-sample source, showing 48000 of it.
    let json = r#"[{"id":7,"name":"T","type":"Audio","volume":1.0,"pan":0.0,"mute":false,"regions":[
            {"id":1,"name":"R","start":0,"len":48000,"source_offset":24000,
             "base_source_offset":0,"base_length":96000,"source_length":48000}]}]"#;
    let tracks = parse_arrange_tracks(json, |samples| samples as f64 / 48000.0);
    assert_eq!(tracks[0].clips[0].trim_start, 0.25);
    assert_eq!(tracks[0].clips[0].trim_end, 0.75);
}

#[test]
fn hitpoint_fields_flow_through_layout_attach_and_conversion() {
    // The layout publishes source_offset / source_length /
    // source_sample_rate but no hitpoints; the mirror map fills
    // the hitpoint set, sorted and deduplicated.
    let json = r#"[{"id":7,"name":"T","type":"Audio","volume":1.0,"pan":0.0,"mute":false,"regions":[
            {"id":1,"name":"R","start":0,"len":48000,"source_offset":24000,
             "source_length":48000,"source_sample_rate":96000}]}]"#;
    let mut tracks = parse_arrange_tracks(json, |samples| samples as f64 / 48000.0);
    let clip = &tracks[0].clips[0];
    assert_eq!(clip.source_offset, 24000);
    assert_eq!(clip.source_length, 48000);
    assert_eq!(clip.source_sample_rate, 96000.0);
    assert!(
        clip.hitpoints.is_empty(),
        "layout JSON carries no hitpoints"
    );

    let mut by_region = std::collections::HashMap::new();
    by_region.insert(1u32, vec![48000u64, 36000, 48000]);
    attach_region_hitpoints(&mut tracks, &by_region);
    assert_eq!(tracks[0].clips[0].hitpoints, vec![36000, 48000]);

    // The with-hitpoints parser reaches the same state in one pass.
    let parsed = try_parse_arrange_tracks_with_hitpoints(
        json,
        |samples| samples as f64 / 48000.0,
        &by_region,
    )
    .expect("fixture parses");
    assert_eq!(parsed[0].clips[0].hitpoints, vec![36000, 48000]);
    assert_eq!(parsed[0].clips[0].source_offset, 24000);

    // Conversion: spf 2.0 (96k source over a 48k timeline), window
    // 24000..72000. Interior points convert and round-trip; points
    // on or outside the trim edges refuse.
    let spf = hitpoint_spf(96000.0, 48000.0).expect("positive rates");
    assert_eq!(spf, 2.0);
    assert_eq!(hitpoint_spf(0.0, 48000.0), None);
    assert_eq!(
        hitpoint_timeline_offset(48000, 24000, 48000, spf),
        Some(12000)
    );
    assert_eq!(hitpoint_source_sample(12000, 24000, spf), Some(48000));
    assert_eq!(hitpoint_timeline_offset(24000, 24000, 48000, spf), None);
    assert_eq!(hitpoint_timeline_offset(72000, 24000, 48000, spf), None);
    assert_eq!(hitpoint_timeline_offset(48000, 24000, 48000, 0.0), None);

    // Neighbour clamping keeps the set strictly increasing inside
    // the interior; a saturated gap refuses the move.
    assert_eq!(
        clamp_hitpoint_source(10, 24000, 48000, None, None),
        Some(24001)
    );
    assert_eq!(
        clamp_hitpoint_source(u64::MAX, 24000, 48000, Some(36000), Some(48000)),
        Some(47999)
    );
    assert_eq!(
        clamp_hitpoint_source(37000, 24000, 48000, Some(36001), Some(36002)),
        None
    );
}

#[test]
fn trim_edge_only_on_wide_clip_edges() {
    // 3.953125 px/beat: clip 0..4 beats spans the header edge x=134
    // to x=149.8125, with 6px handles on either side.
    let geometry = arrange_canvas_geometry(640.0, 124.0, 128.0, 1, 1.0, 0.0);
    let clip = ArrangeClip {
        id: 1,
        name: "a".into(),
        start_beat: 0.0,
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
        pitch_semitones: 0.0,
        warp_ratio: 1.0,
        pitch_preserve_warp: false,
        loop_count: 1,
        muted: false,
        locked: false,
        warp_markers: Vec::new(),
        source_length: 0,
        hitpoints: Vec::new(),
        source_offset: 0,
        source_sample_rate: 0.0,
        comp_takes: Vec::new(),
        gain: 1.0,
    };
    assert_eq!(trim_edge_at(&geometry, &clip, 137.0), Some(TrimEdge::Left));
    assert_eq!(trim_edge_at(&geometry, &clip, 147.0), Some(TrimEdge::Right));
    assert_eq!(trim_edge_at(&geometry, &clip, 142.0), None);
    // A 1-beat clip is narrower than both zones: no trim.
    let narrow = ArrangeClip {
        length_beats: 1.0,
        ..clip
    };
    assert_eq!(
        trim_edge_at(&geometry, &narrow, geometry.x_for_beat(0.5)),
        None
    );
}

#[test]
fn parses_midi_notes_sorted_and_sanitized() {
    let json = r#"[
            {"track_id":1,"pitch":72,"velocity":100,"start_sample":960,"length_samples":240},
            {"track_id":1,"pitch":60,"velocity":0,"start_sample":0,"length_samples":0},
            {"track_id":0,"pitch":200,"velocity":100,"start_sample":0,"length_samples":480}]"#;
    // 480 samples == 1 beat in this fixture's conversion.
    let notes = parse_midi_notes(json, |samples| samples as f64 / 480.0);
    assert_eq!(notes.len(), 3);
    // Sorted by track, then start: track 0 first.
    assert_eq!(notes[0].track_id, 0);
    assert_eq!(notes[0].pitch, 127);
    assert_eq!(notes[1].velocity, 1);
    assert_eq!(notes[1].length_beats, 0.015625);
    assert_eq!(notes[2].start_beat, 2.0);
    assert_eq!(notes[2].probability, 100);
    assert_eq!(notes[2].repeat_count, 1);
    assert!(parse_midi_notes("nope", |_| 0.0).is_empty());
}

#[test]
fn piano_geometry_fits_notes_and_inverts() {
    let notes = vec![
        PianoNote {
            track_id: 0,
            pitch: 60,
            velocity: 100,
            start_beat: 0.0,
            length_beats: 1.0,
            region_id: 0,
            midi_channel: 0,
            articulation: 0,
            lyric: String::new(),
            phoneme: String::new(),
            pitch_curve_cents: Vec::new(),
            vibrato_depth_cents: 0,
            vibrato_rate_millihz: 5_000,
            portamento_samples: 0,
            probability: 100,
            repeat_count: 1,
            take_id: 0,
            voice: 0,
            grace: false,
            stem_up: None,
            fermata: false,
            volta: 0,
            slur_start: false,
            slur_end: false,
            hairpin: 0,
            breath: false,
            ottava: 0,
            ornament: 0,
            arpeggio: false,
            tremolo: 0,
            gliss_start: false,
            gliss_end: false,
            cue: false,
            harmonic: false,
            fingering: 0,
            let_ring: false,
            slash_head: false,
            string_number: 0,
            parenthesized: false,
            note_expression: Vec::new(),
        
            muted: false,},
        PianoNote {
            track_id: 0,
            pitch: 72,
            velocity: 90,
            start_beat: 4.0,
            length_beats: 2.0,
            region_id: 0,
            midi_channel: 0,
            articulation: 0,
            lyric: String::new(),
            phoneme: String::new(),
            pitch_curve_cents: Vec::new(),
            vibrato_depth_cents: 0,
            vibrato_rate_millihz: 5_000,
            portamento_samples: 0,
            probability: 100,
            repeat_count: 1,
            take_id: 0,
            voice: 0,
            grace: false,
            stem_up: None,
            fermata: false,
            volta: 0,
            slur_start: false,
            slur_end: false,
            hairpin: 0,
            breath: false,
            ottava: 0,
            ornament: 0,
            arpeggio: false,
            tremolo: 0,
            gliss_start: false,
            gliss_end: false,
            cue: false,
            harmonic: false,
            fingering: 0,
            let_ring: false,
            slash_head: false,
            string_number: 0,
            parenthesized: false,
            note_expression: Vec::new(),
        
            muted: false,},
    ];
    // 640px / 128 beats = 5 px/beat; pitches 58..74 = 17 rows.
    let geometry = piano_roll_geometry(640.0, 170.0, 128.0, &notes);
    assert_eq!(geometry.px_per_beat, 5.0);
    assert_eq!(geometry.top_pitch, 74);
    assert_eq!(geometry.bottom_pitch, 58);
    assert_eq!(geometry.px_per_pitch, 10.0);
    assert_eq!(geometry.x_for_beat(4.0), 20.0);
    assert_eq!(geometry.beat_at_x(20.0), 4.0);
    assert_eq!(geometry.y_for_pitch(74), 0.0);
    assert_eq!(geometry.pitch_at_y(0.0), 74);
    assert_eq!(geometry.pitch_at_y(165.0), 58);
    // Empty roll shows the default window.
    let empty = piano_roll_geometry(640.0, 130.0, 128.0, &[]);
    assert_eq!((empty.top_pitch, empty.bottom_pitch), (72, 60));
}
