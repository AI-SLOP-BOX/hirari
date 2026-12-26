include!("set_project_scale_diagnostic_json.rs");
include!("add_video_region_json.rs");


#[cfg(test)]
mod chord_pad_tests {
    use crate::HirariCore;

    #[test]
    fn chord_pads_build_diatonic_triads_for_the_project_key() {
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let pads: serde_json::Value =
            serde_json::from_str(&core.chord_pads_json()).expect("pads JSON");
        assert_eq!(pads["ok"], true);
        let entries = pads["pads"].as_array().expect("pads");
        assert_eq!(entries.len(), 8);
        let names: Vec<&str> = entries
            .iter()
            .map(|pad| pad["name"].as_str().expect("name"))
            .collect();
        assert_eq!(names, vec!["C", "Dm", "Em", "F", "G", "Am", "Bdim", "C"]);
        assert_eq!(entries[0]["pitches"], serde_json::json!([60, 64, 67]));
        assert_eq!(entries[1]["pitches"], serde_json::json!([62, 65, 69]));
        assert_eq!(entries[4]["pitches"], serde_json::json!([67, 71, 74]));
        assert_eq!(entries[6]["pitches"], serde_json::json!([71, 74, 77]));
        assert_eq!(entries[7]["pitches"], serde_json::json!([72, 76, 79]));

        // D major shifts every pad with the key.
        assert!(core.set_tonal_scale(2, 0));
        let pads: serde_json::Value =
            serde_json::from_str(&core.chord_pads_json()).expect("pads JSON");
        let entries = pads["pads"].as_array().expect("pads");
        assert_eq!(entries[0]["name"], "D");
        assert_eq!(entries[0]["pitches"], serde_json::json!([62, 66, 69]));
        assert_eq!(entries[6]["name"], "C#dim");

        // C minor: Cm, Ddim, Eb, Fm, Gm, Ab, Bb.
        assert!(core.set_tonal_scale(0, 1));
        let pads: serde_json::Value =
            serde_json::from_str(&core.chord_pads_json()).expect("pads JSON");
        let entries = pads["pads"].as_array().expect("pads");
        let names: Vec<&str> = entries
            .iter()
            .map(|pad| pad["name"].as_str().expect("name"))
            .collect();
        assert_eq!(
            names,
            vec!["Cm", "Ddim", "D#", "Fm", "Gm", "G#", "A#", "Cm"]
        );
        assert_eq!(entries[0]["pitches"], serde_json::json!([60, 63, 67]));
    }

    #[test]
    fn chord_pad_voicing_inverts_and_opens_triads() {
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let voicing_pitches = |voicing: u32, pad: usize| -> serde_json::Value {
            let value: serde_json::Value =
                serde_json::from_str(&core.chord_pads_voicing_json(voicing)).expect("pads JSON");
            assert_eq!(value["ok"], true, "{value}");
            assert_eq!(value["voicing"], voicing);
            value["pads"][pad]["pitches"].clone()
        };
        assert_eq!(voicing_pitches(0, 0), serde_json::json!([60, 64, 67]));
        assert_eq!(voicing_pitches(1, 0), serde_json::json!([64, 67, 72]));
        assert_eq!(voicing_pitches(2, 0), serde_json::json!([67, 72, 76]));
        assert_eq!(voicing_pitches(3, 0), serde_json::json!([60, 67, 76]));
        assert_eq!(voicing_pitches(1, 1), serde_json::json!([65, 69, 74]));
        assert_eq!(voicing_pitches(2, 1), serde_json::json!([69, 74, 77]));
        assert_eq!(voicing_pitches(3, 1), serde_json::json!([62, 69, 77]));
        assert!(core.set_tonal_scale(2, 0));
        assert_eq!(voicing_pitches(2, 0), serde_json::json!([69, 74, 78]));
        let invalid: serde_json::Value =
            serde_json::from_str(&core.chord_pads_voicing_json(4)).expect("pads JSON");
        assert_eq!(invalid["code"], "invalid_voicing");
    }

    #[test]
    fn chord_progressions_follow_the_project_key() {
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let value: serde_json::Value =
            serde_json::from_str(&core.chord_progressions_json()).expect("progressions JSON");
        assert_eq!(value["ok"], true);
        let progressions = value["progressions"].as_array().expect("progressions");
        assert_eq!(progressions.len(), 8);
        let names: Vec<&str> = progressions
            .iter()
            .map(|progression| progression["name"].as_str().expect("name"))
            .collect();
        assert_eq!(
            names,
            vec![
                "Pop",
                "Doo-Wop",
                "Rock",
                "Emotional",
                "Jazz Turnaround",
                "Canon",
                "Folk",
                "Minor Epic"
            ]
        );
        let pop = progressions[0]["chords"].as_array().expect("Pop chords");
        let chord_names: Vec<&str> = pop
            .iter()
            .map(|chord| chord["name"].as_str().expect("chord name"))
            .collect();
        assert_eq!(chord_names, vec!["C", "G", "Am", "F"]);
        assert_eq!(pop[0]["pitches"], serde_json::json!([60, 64, 67]));
        assert_eq!(pop[1]["pitches"], serde_json::json!([67, 71, 74]));
        assert_eq!(pop[2]["pitches"], serde_json::json!([69, 72, 76]));
        assert_eq!(pop[3]["pitches"], serde_json::json!([65, 69, 72]));
        assert_eq!(pop[2]["intervals"], serde_json::json!([0, 3, 7]));

        // D major shifts every chord with the key.
        assert!(core.set_tonal_scale(2, 0));
        let shifted: serde_json::Value =
            serde_json::from_str(&core.chord_progressions_json()).expect("progressions JSON");
        let pop = shifted["progressions"][0]["chords"]
            .as_array()
            .expect("Pop chords");
        let chord_names: Vec<&str> = pop
            .iter()
            .map(|chord| chord["name"].as_str().expect("chord name"))
            .collect();
        assert_eq!(chord_names, vec!["D", "A", "Bm", "G"]);
        assert_eq!(pop[0]["pitches"], serde_json::json!([62, 66, 69]));

        // C minor keeps the degree shape diatonic to the minor scale.
        assert!(core.set_tonal_scale(0, 1));
        let minor: serde_json::Value =
            serde_json::from_str(&core.chord_progressions_json()).expect("progressions JSON");
        let pop = minor["progressions"][0]["chords"]
            .as_array()
            .expect("Pop chords");
        let chord_names: Vec<&str> = pop
            .iter()
            .map(|chord| chord["name"].as_str().expect("chord name"))
            .collect();
        assert_eq!(chord_names, vec!["Cm", "Gm", "G#", "Fm"]);
        assert_eq!(pop[0]["pitches"], serde_json::json!([60, 63, 67]));
    }
}

#[cfg(test)]
mod tonal_scale_snap_tests {
    use crate::HirariCore;

    #[test]
    fn nearest_tonal_scale_pitch_snaps_to_the_project_scale() {
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.set_tonal_scale(0, 0));
        // C major: C#/F#/G# snap to the lower neighbour on ties.
        assert_eq!(core.nearest_tonal_scale_pitch(60), 60);
        assert_eq!(core.nearest_tonal_scale_pitch(61), 60);
        assert_eq!(core.nearest_tonal_scale_pitch(63), 62);
        assert_eq!(core.nearest_tonal_scale_pitch(66), 65);
        assert_eq!(core.nearest_tonal_scale_pitch(70), 69);
        assert_eq!(core.nearest_tonal_scale_pitch(-5), 0);
        assert_eq!(core.nearest_tonal_scale_pitch(200), 127);

        // C minor keeps D# (63) and snaps D#/E# neighbours to it.
        assert!(core.set_tonal_scale(0, 1));
        assert_eq!(core.nearest_tonal_scale_pitch(63), 63);
        assert_eq!(core.nearest_tonal_scale_pitch(61), 60);
        assert_eq!(core.nearest_tonal_scale_pitch(66), 65);
    }
}

#[cfg(test)]
mod project_scale_diagnostic_tests {
    /// The diagnostic engine mirror must refuse the same scale indices
    /// `set_tonal_scale` refuses (11 and above, plus negatives), instead of
    /// reporting success and storing a scale no other admission path takes.
    /// The accepted boundaries (root 0..=11, scale 0..=10) stay admitted.
    #[test]
    fn diagnostic_scale_gate_matches_the_shared_scale_range() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        for rejected in [11, 32, -1] {
            let diagnostic: serde_json::Value =
                serde_json::from_str(&core.set_project_scale_diagnostic_json(0, rejected))
                    .expect("project scale diagnostic must be JSON");
            assert_eq!(
                diagnostic["code"], "invalid_project_scale",
                "scale_type {rejected} must be refused"
            );
        }
        for (root, accepted) in [(0, 0), (11, 10)] {
            let diagnostic: serde_json::Value =
                serde_json::from_str(&core.set_project_scale_diagnostic_json(root, accepted))
                    .expect("project scale diagnostic must be JSON");
            assert_eq!(
                diagnostic["ok"], true,
                "root {root} scale_type {accepted} must stay admitted: {diagnostic}"
            );
        }
    }
}
