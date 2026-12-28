

#[test]
fn note_at_hits_pitch_and_beat() {
    let notes = vec![
        PianoNote {
            track_id: 0,
            region_id: 0,
            pitch: 60,
            midi_channel: 0,
            articulation: 0,
            velocity: 100,
            start_beat: 0.0,
            length_beats: 1.0,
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
            region_id: 0,
            pitch: 72,
            midi_channel: 0,
            articulation: 0,
            velocity: 90,
            start_beat: 4.0,
            length_beats: 2.0,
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
    let geometry = piano_roll_geometry(640.0, 170.0, 128.0, &notes);
    // Pitch 72 is the top row's 3rd line down (74,73,72): y=25 hits it
    // at beat 5 (x=25).
    assert_eq!(note_at(&notes, &geometry, 25.0, 25.0), Some(1));
    assert_eq!(note_at(&notes, &geometry, 25.0, 5.0), None);
}

#[test]
fn plugin_names_follow_the_builtin_chain() {
    assert_eq!(plugin_name(0, 0), "Hirari Limiter");
    assert_eq!(plugin_name(3, 0), "Tube Saturation");
    assert_eq!(plugin_name(11, 0), "Hirari EQ");
    assert_eq!(plugin_name(99, 4), "Plugin 5");
}

#[test]
fn parses_automation_points_clamped_and_filtered() {
    // 48000 samples == 1 beat here. Volume clamps to 0..2, pan to
    // -1..1; a non-integer sample time drops.
    let json = r#"[{"id":7,"name":"T","type":"Audio","volume":1.0,"pan":0.0,"mute":false,
            "volume_automation":[{"time":48000,"value":1.5,"curve":0.5},{"time":96000,"value":3.0,"curve":0.0},{"time":48000.5,"value":1.0,"curve":0.0}],
            "pan_automation":[{"time":48000,"value":-2.0,"curve":0.0}]}]"#;
    let tracks = parse_arrange_tracks(json, |samples| samples as f64 / 48000.0);
    assert_eq!(tracks[0].volume_automation.len(), 2);
    assert_eq!(tracks[0].volume_automation[0].beat, 1.0);
    assert_eq!(tracks[0].volume_automation[0].value, 1.5);
    assert_eq!(
        tracks[0].volume_automation[0].curve,
        hirari_core_bridge::project_contracts::Curve::Shortcut(0.5)
    );
    assert_eq!(tracks[0].volume_automation[1].value, 2.0);
    assert_eq!(tracks[0].pan_automation.len(), 1);
    assert_eq!(tracks[0].pan_automation[0].value, -1.0);
}

/// Layout JSON for one track whose volume lane is the given native
/// `[time, value, curve]` triples (48000 samples == 1 beat in tests).
fn layout_json_from_native(native: &[f64]) -> String {
    let points = native
        .chunks_exact(3)
        .map(|chunk| {
            format!(
                r#"{{"time":{},"value":{},"curve":{}}}"#,
                chunk[0], chunk[1], chunk[2]
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        r#"[{{"id":7,"name":"T","type":"Audio","volume":1.0,"pan":0.0,"mute":false,"volume_automation":[{points}],"pan_automation":[]}}]"#
    )
}

fn seeded_shaped_points() -> Vec<AutomationPoint> {
    use hirari_core_bridge::project_contracts::{Curve, Point, Shape};
    let json = r#"[{"id":7,"name":"T","type":"Audio","volume":1.0,"pan":0.0,"mute":false,
        "volume_automation":[
            {"time":48000,"value":0.5,"curve":{"kind":"step"}},
            {"time":96000,"value":1.0,"curve":{"kind":"bezier","p":[{"x":0.25,"y":0.1},{"x":0.75,"y":0.9}]}},
            {"time":144000,"value":1.5,"curve":0.5},
            {"time":192000,"value":0.75,"curve":-0.25}],
        "pan_automation":[]}]"#;
    let tracks = parse_arrange_tracks(json, |samples| samples as f64 / 48000.0);
    let points = tracks[0].volume_automation.clone();
    assert_eq!(points.len(), 4);
    assert_eq!(points[0].curve, Curve::Shaped(Shape::Step));
    assert_eq!(
        points[1].curve,
        Curve::Shaped(Shape::Bezier {
            p: [Point { x: 0.25, y: 0.1 }, Point { x: 0.75, y: 0.9 }]
        })
    );
    assert_eq!(points[2].curve, Curve::Shortcut(0.5));
    assert_eq!(points[3].curve, Curve::Shortcut(-0.25));
    points
}

#[test]
fn automation_points_without_curve_field_parse_as_core_default() {
    use hirari_core_bridge::project_contracts::Curve;
    // Older saves carry no curve field at all.
    let json = r#"[{"id":7,"name":"T","type":"Audio","volume":1.0,"pan":0.0,"mute":false,
        "volume_automation":[{"time":48000,"value":1.25}],
        "pan_automation":[{"time":48000,"value":0.25}]}]"#;
    let tracks = parse_arrange_tracks(json, |samples| samples as f64 / 48000.0);
    assert_eq!(tracks[0].volume_automation[0].curve, Curve::Shortcut(0.0));
    assert_eq!(tracks[0].volume_automation[0].curve, Curve::default());
    assert_eq!(tracks[0].pan_automation[0].curve, Curve::default());
}

#[test]
fn dragging_an_automation_point_preserves_other_points_curves() {
    use hirari_core_bridge::project_contracts::Curve;
    let mut points = seeded_shaped_points();
    // Drag the third point's value (the commit path packs the whole lane).
    points[2].value = 1.25;
    let native = pack_automation_points(&points, |beat| beat * 48000.0);
    let parsed = parse_arrange_tracks(&layout_json_from_native(&native), |s| s as f64 / 48000.0);
    let lane = &parsed[0].volume_automation;
    // Untouched Shortcut curves survive byte-identically (including the
    // final point, whose weight the native lane stores as written).
    let at_beat_3 = lane.iter().find(|p| p.beat == 3.0).expect("beat 3 point");
    assert_eq!(at_beat_3.value, 1.25);
    assert_eq!(at_beat_3.curve, Curve::Shortcut(0.5));
    let at_beat_4 = lane.iter().find(|p| p.beat == 4.0).expect("beat 4 point");
    assert_eq!(at_beat_4.curve, Curve::Shortcut(-0.25));
    // The Step segment baked to held sub-points, jumping only at beat 2.
    for point in lane.iter().filter(|p| p.beat > 1.0 && p.beat < 2.0) {
        assert_eq!(point.value, 0.5, "step must hold until the segment end");
    }
    assert_eq!(lane.iter().find(|p| p.beat == 2.0).unwrap().value, 1.0);
    // The Bézier segment baked eased: below the linear chord at beat 2.25.
    let at_quarter = lane.iter().find(|p| p.beat == 2.25).expect("baked point");
    let linear = 1.0 + (1.25 - 1.0) * 0.25;
    assert!(at_quarter.value > 1.0 && at_quarter.value < linear as f32);
}

#[test]
fn deleting_an_automation_point_preserves_survivor_curves() {
    use hirari_core_bridge::project_contracts::Curve;
    let mut points = seeded_shaped_points();
    points.remove(1);
    let native = pack_automation_points(&points, |beat| beat * 48000.0);
    let parsed = parse_arrange_tracks(&layout_json_from_native(&native), |s| s as f64 / 48000.0);
    let lane = &parsed[0].volume_automation;
    assert_eq!(
        lane.iter().find(|p| p.beat == 3.0).unwrap().curve,
        Curve::Shortcut(0.5)
    );
    assert_eq!(
        lane.iter().find(|p| p.beat == 4.0).unwrap().curve,
        Curve::Shortcut(-0.25)
    );
    // Survivor Step now drives beat 1 -> 3 and still holds its value.
    for point in lane.iter().filter(|p| p.beat > 1.0 && p.beat < 3.0) {
        assert_eq!(point.value, 0.5);
    }
    assert_eq!(lane.iter().find(|p| p.beat == 3.0).unwrap().value, 1.5);
}

#[test]
fn automation_stroke_sampling_matches_evaluator_semantics() {
    use hirari_core_bridge::project_contracts::{Curve, Point, Shape};
    // Step holds the left value, then jumps at the segment end.
    let step = Curve::Shaped(Shape::Step);
    assert_eq!(automation_segment_value(0.25, 1.75, 0.0, step), 0.25);
    assert_eq!(automation_segment_value(0.25, 1.75, 0.99, step), 0.25);
    assert_eq!(automation_segment_value(0.25, 1.75, 1.0, step), 1.75);
    // Linear and Shortcut(0) are the identity; Shortcut follows the sigmoid.
    assert_eq!(
        automation_segment_value(0.0, 1.0, 0.37, Curve::Shaped(Shape::Linear)),
        0.37
    );
    assert_eq!(eased_amount(Curve::Shortcut(0.0), 0.37), 0.37);
    assert_eq!(eased_amount(Curve::Shortcut(1.0), 0.25), 0.34375);
    // Bézier: endpoints exact, slow start / fast finish for the canonical ease.
    let bezier = Curve::Shaped(Shape::Bezier {
        p: [Point { x: 0.25, y: 0.1 }, Point { x: 0.75, y: 0.9 }],
    });
    assert_eq!(eased_amount(bezier, 0.0), 0.0);
    assert_eq!(eased_amount(bezier, 1.0), 1.0);
    assert!(
        eased_amount(bezier, 0.25) < 0.25,
        "slow start must sit below linear"
    );
    assert!(
        eased_amount(bezier, 0.75) > 0.75,
        "fast finish must sit above linear"
    );
    assert!((eased_amount(bezier, 0.5) - 0.5).abs() < 1e-6);
}

#[test]
fn cycle_curve_walks_shortcut_linear_step_bezier() {
    use hirari_core_bridge::project_contracts::{Curve, Point, Shape};
    let linear = cycle_curve(Curve::Shortcut(0.5));
    assert_eq!(linear, Curve::Shaped(Shape::Linear));
    let step = cycle_curve(linear);
    assert_eq!(step, Curve::Shaped(Shape::Step));
    let bezier = cycle_curve(step);
    assert_eq!(
        bezier,
        Curve::Shaped(Shape::Bezier {
            p: [Point { x: 0.25, y: 0.1 }, Point { x: 0.75, y: 0.9 }]
        })
    );
    assert_eq!(cycle_curve(bezier), Curve::default());
    assert!(curve_shape_name(step).contains("Step"));
    assert!(curve_shape_name(Curve::Shortcut(0.5)).contains("Shortcut"));
}

#[test]
fn parses_audio_devices() {
    let json =
        r#"[{"id":12,"name":"Built-in Output"},{"id":13,"name":"USB Mic","uid":"coreaudio:0x1f"}]"#;
    let devices = parse_audio_devices(json);
    assert_eq!(devices.len(), 2);
    assert_eq!(devices[1].id, 13);
    assert_eq!(devices[1].name, "USB Mic");
    assert_eq!(devices[1].uid, "coreaudio:0x1f");
    assert_eq!(devices[0].uid, "", "catalogs without UIDs parse as empty");
    assert!(parse_audio_devices("nope").is_empty());
}

#[test]
fn parses_preview_catalog() {
    let json = r#"{"ok":true,"assets":[
            {"id":5,"name":"Kick","path":"/snd/kick.wav","sample_rate":48000,"size":12345},
            {"id":6,"name":"","path":"/snd/snare.wav"}]}"#;
    let assets = parse_preview_catalog(json);
    assert_eq!(assets.len(), 2);
    assert_eq!(assets[0].id, 5);
    assert_eq!(assets[0].size_bytes, 12345);
    assert_eq!(assets[1].name, "Audio");
    assert!(parse_preview_catalog("nope").is_empty());
}

#[test]
fn last_clip_end_spans_all_lanes() {
    let tracks = vec![
        ArrangeTrack {
            id: 1,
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
            clips: vec![ArrangeClip {
                id: 1,
                name: "a".into(),
                start_beat: 2.0,
                length_beats: 3.0,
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
            }],
        },
        ArrangeTrack {
            id: 2,
            name: "B".into(),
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
            clips: vec![ArrangeClip {
                id: 2,
                name: "b".into(),
                start_beat: 10.0,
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
            }],
        },
    ];
    assert_eq!(last_clip_end(&tracks), 14.0);
}

#[test]
fn clip_gain_line_maps_gain_to_the_body_and_back() {
    // gain 0 -> bottom edge, 1 -> middle, 2 -> top edge; the inverse must
    // round-trip so a drag writes what the drawn line shows.
    let lane_top = 100.0_f32;
    let lane_height = 40.0_f32;
    for gain in [0.0_f32, 0.5, 1.0, 1.5, 2.0] {
        let y = clip_gain_line_y(lane_top, lane_height, gain);
        let back = clip_gain_at_y(lane_top, lane_height, y);
        assert!(
            (back - gain).abs() < 0.01,
            "gain {gain} must round-trip through the line, got {back}"
        );
    }
    let unity = clip_gain_line_y(lane_top, lane_height, 1.0);
    let bottom = clip_gain_line_y(lane_top, lane_height, 0.0);
    let top = clip_gain_line_y(lane_top, lane_height, 2.0);
    assert!(top < unity && unity < bottom, "higher gain draws higher");
}

#[test]
fn clip_fade_handles_hit_only_at_the_boundary() {
    let geometry = arrange_canvas_geometry(800.0, 300.0, 32.0, 2, 4.0, 0.0);
    let lane_top = geometry.y_for_lane(0);
    let clip = ArrangeClip {
        id: 5,
        name: "Take".to_owned(),
        start_beat: 0.0,
        length_beats: 16.0,
        midi: false,
        midi_onsets: None,
        sync_group: 0,
        trim_start: 0.0,
        trim_end: 1.0,
        reverse: false,
        fade_in: 0.25,
        fade_out: 0.1,
        fade_in_shape: 0,
        fade_out_shape: 0,
        warp_ratio: 1.0,
        pitch_preserve_warp: true,
        gain: 1.0,
        loop_count: 1,
        muted: false,
        locked: false,
        warp_markers: Vec::new(),
        source_length: 0,
        hitpoints: Vec::new(),
        source_offset: 0,
        source_sample_rate: 0.0,
        comp_takes: Vec::new(),
        pitch_semitones: 0.0,
    };
    let (clip_x, clip_y, clip_width, _) =
        clip_body_rect(&geometry, lane_top, geometry.lane_height, &clip);
    let fade_in_x = clip_x + clip.fade_in * clip_width;
    let hit = clip_fade_handle_at(
        &geometry,
        lane_top,
        geometry.lane_height,
        &clip,
        fade_in_x,
        clip_y + 2.0,
    );
    assert_eq!(
        hit,
        Some(ClipFadeEdge::In),
        "fade-in handle must be grabbable"
    );
    let fade_out_x = clip_x + clip_width - clip.fade_out * clip_width;
    let hit = clip_fade_handle_at(
        &geometry,
        lane_top,
        geometry.lane_height,
        &clip,
        fade_out_x,
        clip_y + 2.0,
    );
    assert_eq!(
        hit,
        Some(ClipFadeEdge::Out),
        "fade-out handle must be grabbable"
    );
    let miss = clip_fade_handle_at(
        &geometry,
        lane_top,
        geometry.lane_height,
        &clip,
        clip_x + clip_width * 0.5,
        clip_y + 2.0,
    );
    assert_eq!(miss, None, "the clip middle is not a fade handle");
    // The gain line of the selected clip is a grab target across its width.
    assert!(
        clip_gain_handle_at(
            &geometry,
            lane_top,
            geometry.lane_height,
            &clip,
            clip_x + clip_width * 0.5,
            clip_gain_line_y(lane_top, geometry.lane_height, clip.gain)
        ),
        "the gain line must be grabbable"
    );
    assert!(
        !clip_gain_handle_at(
            &geometry,
            lane_top,
            geometry.lane_height,
            &clip,
            clip_x + clip_width * 0.5,
            lane_top + 0.5,
        ),
        "outside the clip body the gain line is not grabbable"
    );
}

#[test]
fn cycle_drag_snaps_and_spans_either_direction() {
    assert_eq!(snap_beats(3.97, 1.0), 4.0, "quarter snap rounds to the bar");
    assert_eq!(snap_beats(2.24, 0.25), 2.25);
    assert_eq!(snap_beats(1.49, 0.0), 0.0, "degenerate steps stay stable");
    // Dragging left of the anchor still produces start < end.
    assert_eq!(cycle_range_from_drag(8.0, 4.0), Some((4.0, 8.0)));
    assert_eq!(cycle_range_from_drag(4.0, 8.0), Some((4.0, 8.0)));
    // A plain ruler click without a span must not rewrite the brace.
    assert_eq!(cycle_range_from_drag(4.0, 4.0), None);
}

#[test]
fn comping_crossfade_parses_from_current_comp() {
    let json = r#"{"takes":[],"current_comp":[{"take_id":1,"crossfade_samples":2048}]}"#;
    assert_eq!(parse_comping_crossfade(json), Some(0.5));
    // No comp segment: no seeding value.
    assert_eq!(
        parse_comping_crossfade(r#"{"takes":[],"current_comp":[]}"#),
        None
    );
    assert_eq!(parse_comping_crossfade("not json"), None);
}

#[test]
fn try_parse_arrange_tracks_distinguishes_failure_empty_and_fixture() {
    // Malformed input is a failure the poll mirror can keep last-good
    // on; a well-formed empty layout is a legitimate empty publish.
    assert!(try_parse_arrange_tracks("not json", |_| 0.0).is_none());
    let empty = try_parse_arrange_tracks("[]", |_| 0.0).expect("[] must parse");
    assert!(empty.is_empty());
    let json = r#"[{"id":7,"name":"Drums","type":"Audio","volume":0.5,"pan":0.0,"mute":false,"regions":[{"id":1,"name":"Kick","start":0,"len":48000}]}]"#;
    let tracks = try_parse_arrange_tracks(json, |samples| samples as f64 / 48000.0)
        .expect("fixture must parse");
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].id, 7);
    assert_eq!(tracks[0].clips.len(), 1);
    // The legacy wrapper keeps its unwrap-to-empty contract.
    assert!(parse_arrange_tracks("not json", |_| 0.0).is_empty());
    assert!(parse_arrange_tracks("[]", |_| 0.0).is_empty());
}

#[test]
fn try_parse_midi_notes_with_onsets_distinguishes_failure_empty_and_fixture() {
    assert!(try_parse_midi_notes_with_onsets("nope", |_| 0.0).is_none());
    assert!(try_parse_midi_notes_with_onsets("[]", |_| 0.0).is_some_and(|notes| notes.is_empty()));
    let json =
        r#"[{"track_id":3,"pitch":60,"velocity":90,"start_sample":960,"length_samples":480}]"#;
    let notes = try_parse_midi_notes_with_onsets(json, |samples| samples as f64 / 480.0)
        .expect("fixture must parse");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].0.track_id, 3);
    assert_eq!(notes[0].0.start_beat, 2.0);
    assert_eq!(notes[0].1, 960, "the onset sample rides along");
    // The legacy wrapper keeps its unwrap-to-empty contract.
    assert!(parse_midi_notes_with_onsets("nope", |_| 0.0).is_empty());
}

#[test]
fn try_parse_comping_takes_distinguishes_failure_empty_and_fixture() {
    assert!(try_parse_comping_takes("not json").is_err());
    assert!(try_parse_comping_takes(r#"{"takes":[],"current_comp":[]}"#)
        .expect("empty comp must parse")
        .is_empty());
    let takes = try_parse_comping_takes(
        r#"{"takes":[{"id":4,"name":"Take A","start_sample":10,"end_sample":20}],"current_comp":[]}"#,
    )
    .expect("fixture must parse");
    assert_eq!(takes.len(), 1);
    assert_eq!(takes[0].id, 4);
    assert_eq!(takes[0].name, "Take A");
    // The legacy wrapper keeps its unwrap-to-empty contract.
    assert!(parse_comping_takes("not json").is_empty());
}

#[test]
fn try_parse_markers_and_sections_distinguish_failure_empty_and_fixture() {
    assert!(try_parse_markers("not json").is_none());
    assert!(try_parse_markers("[]").is_some_and(|markers| markers.is_empty()));
    let markers =
        try_parse_markers(r#"[{"id":1,"label":"A","beat":4.0}]"#).expect("fixture must parse");
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0].label, "A");

    assert!(try_parse_arranger_sections("not json", |_| 0.0).is_none());
    assert!(try_parse_arranger_sections("[]", |_| 0.0).is_some_and(|sections| sections.is_empty()));
    let sections = try_parse_arranger_sections(
        r#"[{"id":2,"name":"Verse","start_sample":0,"end_sample":96000}]"#,
        |samples| samples as f64 / 48000.0,
    )
    .expect("fixture must parse");
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].name, "Verse");
    assert_eq!(sections[0].end_beat, 2.0);
}
