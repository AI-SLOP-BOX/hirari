impl HirariCore {
    pub fn set_project_scale_diagnostic_json(&self, root: i32, scale_type: i32) -> String {
        // The engine copy must admit exactly what `set_tonal_scale` admits
        // (`ScaleTypeRust::from_index`, 0..=10): a wider gate here would
        // report success for scales the Core copy, project validation, and
        // project loading all refuse.
        if !(0..=11).contains(&root)
            || u32::try_from(scale_type)
                .ok()
                .and_then(|index| crate::tonal_sync::ScaleTypeRust::from_index(index))
                .is_none()
        {
            return serde_json::to_string(
                &crate::bridge_error::BridgeError::new(
                    "invalid_project_scale",
                    "root or scale type is outside the supported range",
                )
                .at_generation(self.project_generation()),
            )
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned());
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        if engine.set_project_scale(root, scale_type) {
            return format!("{{\"ok\":true,\"operation\":\"set_project_scale\",\"root\":{root},\"scale_type\":{scale_type}}}");
        }
        serde_json::to_string(
            &crate::bridge_error::BridgeError::new(
                "project_scale_rejected",
                "project scale was rejected by the native engine",
            )
            .at_generation(self.project_generation()),
        )
        .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    // Telemetry
    pub fn get_all_peaks_l(&self, out: &mut Vec<f32>) {
        if let Some(e) = self.engine_opt() {
            let pks = crate::engine_analysis_reads::track_peaks_l(crate::get_unified_engine(e));
            out.clear();
            out.extend(pks);
        }
    }

    pub fn get_all_peaks_r(&self, out: &mut Vec<f32>) {
        if let Some(e) = self.engine_opt() {
            let pks = crate::engine_analysis_reads::track_peaks_r(crate::get_unified_engine(e));
            out.clear();
            out.extend(pks);
        }
    }

    pub fn get_cpu_total(&self) -> f32 {
        self.engine_opt().map_or(0.0, |e| {
            crate::engine_analysis_reads::runtime_telemetry(e, crate::get_unified_engine(e))[0]
                * 100.0
        })
    }
    pub fn get_buffer_size(&self) -> u32 {
        self.engine_opt()
            .map_or(0, |e| crate::engine_config::block_frames(e))
    }
    pub fn get_latency_ms(&self) -> f32 {
        self.engine_opt().map_or(0.0, |e| {
            crate::engine_analysis_reads::latency_ms(crate::get_unified_engine(e))
        })
    }
    pub fn get_track_latency_ms(&self, track_id: u32) -> f32 {
        self.engine_opt().map_or(0.0, |e| {
            crate::engine_analysis_reads::track_latency_ms(crate::get_unified_engine(e), track_id)
        })
    }

    pub fn get_track_pdc_compensation_ms(&self, track_id: u32) -> f32 {
        self.engine_opt().map_or(0.0, |e| {
            crate::engine_analysis_reads::track_pdc_compensation_ms(
                crate::get_unified_engine(e),
                track_id,
            )
        })
    }

    pub fn set_low_latency_mode(&self, active: bool) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.set_low_latency_mode(active))
    }

    pub fn low_latency_mode(&self) -> bool {
        self.engine_opt()
            .is_some_and(|engine| engine.low_latency_mode())
    }

    /// Sets the project-wide root + scale.
    ///
    /// Returns `false` for an index outside `0..=10`, which is what the C++
    /// bridge did. Index 11 (`PentatonicMinor`) is a declared enum variant
    /// that this range can never reach, so it stays refused rather than
    /// silently becoming selectable after the port.
    pub fn set_tonal_scale(&self, root: i32, scale_type: u32) -> bool {
        let Some(scale) = crate::tonal_sync::ScaleTypeRust::from_index(scale_type) else {
            return false;
        };
        let Ok(mut tonal) = self.tonal.lock() else {
            return false;
        };
        tonal.set_scale(root, scale);
        true
    }

    pub fn is_note_in_tonal_scale(&self, midi_note: i32) -> bool {
        self.tonal
            .lock()
            .is_ok_and(|tonal| tonal.is_note_in_scale(midi_note))
    }

    /// Nearest pitch inside the current project tonal scale (Scale
    /// Assistant snapping): in-scale pitches stay unchanged, and an
    /// equidistant pair prefers the lower pitch. Values outside
    /// 0..=127 clamp to that range first.
    /// Diatonic chord pads for the current project key: eight pads
    /// built by stacking the scale's degrees into triads (root, third,
    /// fifth; scale degrees wrap into the next octave for pads beyond
    /// the scale length). Each pad carries its MIDI pitches, chord
    /// name, root pitch class, and the quality index accepted by the
    /// chord generator (0 major, 1 minor, 2 diminished).
    pub fn chord_pads_json(&self) -> String {
        self.chord_pads_voicing_json(0)
    }

    /// Diatonic chord pads with a voicing applied to every pad:
    /// 0 root position, 1 first inversion, 2 second inversion,
    /// 3 open voicing (root, fifth, third an octave up).
    pub fn chord_pads_voicing_json(&self, voicing: u32) -> String {
        if voicing > 3 {
            return r#"{"ok":false,"code":"invalid_voicing"}"#.to_owned();
        }
        let Ok(tonal) = self.tonal.lock() else {
            return r#"{"ok":false,"code":"tonal_unavailable"}"#.to_owned();
        };
        let root = tonal.root_note.rem_euclid(12);
        let mask = tonal.scale_type.scale_mask();
        let scale_type_index = match tonal.scale_type {
            crate::tonal_sync::ScaleTypeRust::Major => 0,
            crate::tonal_sync::ScaleTypeRust::Minor => 1,
            crate::tonal_sync::ScaleTypeRust::HarmonicMinor => 2,
            crate::tonal_sync::ScaleTypeRust::MelodicMinor => 3,
            crate::tonal_sync::ScaleTypeRust::Dorian => 4,
            crate::tonal_sync::ScaleTypeRust::Phrygian => 5,
            crate::tonal_sync::ScaleTypeRust::Lydian => 6,
            crate::tonal_sync::ScaleTypeRust::Mixolydian => 7,
            crate::tonal_sync::ScaleTypeRust::Aeolian => 8,
            crate::tonal_sync::ScaleTypeRust::Locrian => 9,
            crate::tonal_sync::ScaleTypeRust::PentatonicMajor => 10,
            crate::tonal_sync::ScaleTypeRust::PentatonicMinor => 11,
        };
        let degrees: Vec<i32> = (0..12)
            .filter(|degree| (mask & (1u16 << degree)) != 0)
            .collect();
        if degrees.len() < 3 {
            return r#"{"ok":false,"code":"scale_too_sparse"}"#.to_owned();
        }
        const NOTE_NAMES: [&str; 12] = [
            "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
        ];
        let scale_length = degrees.len() as i32;
        let mut pads = Vec::with_capacity(8);
        for index in 0..8usize {
            let degree = index as i32 % scale_length;
            let octave_shift = (index as i32 / scale_length) * 12;
            let root_pc = (root + degrees[degree as usize]) % 12;
            let third_pc = (root + degrees[((degree + 2) % scale_length) as usize]) % 12;
            let fifth_pc = (root + degrees[((degree + 4) % scale_length) as usize]) % 12;
            let third = (third_pc - root_pc).rem_euclid(12);
            let fifth = (fifth_pc - root_pc).rem_euclid(12);
            let (quality, suffix) = match (third, fifth) {
                (3, 7) => (1u32, "m"),
                (3, 6) => (2u32, "dim"),
                _ => (0u32, ""),
            };
            let root_midi = (60 + root_pc + octave_shift).clamp(0, 127);
            let mut voiced: Vec<i32> = [root_midi, root_midi + third, root_midi + fifth]
                .into_iter()
                .filter(|pitch| (0..=127).contains(pitch))
                .collect();
            voiced.sort_unstable();
            match voicing {
                1 if voiced.len() >= 3 => {
                    let root_note = voiced.remove(0);
                    voiced.push(root_note + 12);
                }
                2 if voiced.len() >= 3 => {
                    let root_note = voiced.remove(0);
                    let third_note = voiced.remove(0);
                    voiced.push(root_note + 12);
                    voiced.push(third_note + 12);
                }
                3 if voiced.len() >= 3 => {
                    let middle = voiced.remove(1);
                    voiced.push(middle + 12);
                }
                _ => {}
            }
            voiced.sort_unstable();
            voiced.retain(|pitch| (0..=127).contains(pitch));
            let pitches = voiced;
            pads.push(serde_json::json!({
                "index": index,
                "degree": index + 1,
                "root": root_midi,
                "root_pc": root_pc,
                "quality": quality,
                "name": format!("{}{}", NOTE_NAMES[root_pc as usize], suffix),
                "intervals": [0, third, fifth],
                "pitches": pitches,
            }));
        }
        serde_json::json!({
            "ok": true,
            "root": root,
            "scale_type": scale_type_index,
            "voicing": voicing,
            "pads": pads,
        })
        .to_string()
    }

    /// Diatonic chord progression presets (Chord Assistant style) for the
    /// current project key. Each progression is four chord degrees in the
    /// scale, expanded with the same triad builder as `chord_pads_json` so
    /// the inserted harmony follows the key, mode and scale length.
    pub fn chord_progressions_json(&self) -> String {
        let Ok(tonal) = self.tonal.lock() else {
            return r#"{"ok":false,"code":"tonal_unavailable"}"#.to_owned();
        };
        let root = tonal.root_note.rem_euclid(12);
        let mask = tonal.scale_type.scale_mask();
        let scale_type_index = match tonal.scale_type {
            crate::tonal_sync::ScaleTypeRust::Major => 0,
            crate::tonal_sync::ScaleTypeRust::Minor => 1,
            crate::tonal_sync::ScaleTypeRust::HarmonicMinor => 2,
            crate::tonal_sync::ScaleTypeRust::MelodicMinor => 3,
            crate::tonal_sync::ScaleTypeRust::Dorian => 4,
            crate::tonal_sync::ScaleTypeRust::Phrygian => 5,
            crate::tonal_sync::ScaleTypeRust::Lydian => 6,
            crate::tonal_sync::ScaleTypeRust::Mixolydian => 7,
            crate::tonal_sync::ScaleTypeRust::Aeolian => 8,
            crate::tonal_sync::ScaleTypeRust::Locrian => 9,
            crate::tonal_sync::ScaleTypeRust::PentatonicMajor => 10,
            crate::tonal_sync::ScaleTypeRust::PentatonicMinor => 11,
        };
        let degrees: Vec<i32> = (0..12)
            .filter(|degree| (mask & (1u16 << degree)) != 0)
            .collect();
        if degrees.len() < 3 {
            return r#"{"ok":false,"code":"scale_too_sparse"}"#.to_owned();
        }
        const NOTE_NAMES: [&str; 12] = [
            "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
        ];
        let scale_length = degrees.len() as i32;
        let chord_for = |degree_index: usize| -> serde_json::Value {
            let degree = degree_index as i32 % scale_length;
            let octave_shift = (degree_index as i32 / scale_length) * 12;
            let root_pc = (root + degrees[degree as usize]) % 12;
            let third_pc = (root + degrees[((degree + 2) % scale_length) as usize]) % 12;
            let fifth_pc = (root + degrees[((degree + 4) % scale_length) as usize]) % 12;
            let third = (third_pc - root_pc).rem_euclid(12);
            let fifth = (fifth_pc - root_pc).rem_euclid(12);
            let (quality, suffix) = match (third, fifth) {
                (3, 7) => (1u32, "m"),
                (3, 6) => (2u32, "dim"),
                _ => (0u32, ""),
            };
            let root_midi = (60 + root_pc + octave_shift).clamp(0, 127);
            let pitches: Vec<i32> = [root_midi, root_midi + third, root_midi + fifth]
                .into_iter()
                .filter(|pitch| (0..=127).contains(pitch))
                .collect();
            serde_json::json!({
                "index": degree_index,
                "degree": degree_index + 1,
                "root": root_midi,
                "root_pc": root_pc,
                "quality": quality,
                "name": format!("{}{}", NOTE_NAMES[root_pc as usize], suffix),
                "intervals": [0, third, fifth],
                "pitches": pitches,
            })
        };
        const PROGRESSIONS: [(&str, [usize; 4]); 8] = [
            ("Pop", [0, 4, 5, 3]),
            ("Doo-Wop", [0, 5, 3, 4]),
            ("Rock", [0, 3, 4, 3]),
            ("Emotional", [5, 3, 0, 4]),
            ("Jazz Turnaround", [1, 4, 0, 4]),
            ("Canon", [0, 4, 5, 2]),
            ("Folk", [0, 5, 1, 4]),
            ("Minor Epic", [0, 5, 2, 6]),
        ];
        let progressions: Vec<serde_json::Value> = PROGRESSIONS
            .iter()
            .enumerate()
            .map(|(index, (name, prog_degrees))| {
                let chords: Vec<serde_json::Value> = prog_degrees
                    .iter()
                    .map(|&degree| chord_for(degree))
                    .collect();
                serde_json::json!({
                    "index": index,
                    "name": name,
                    "degrees": prog_degrees,
                    "chords": chords,
                })
            })
            .collect();
        serde_json::json!({
            "ok": true,
            "root": root,
            "scale_type": scale_type_index,
            "progressions": progressions,
        })
        .to_string()
    }

    pub fn nearest_tonal_scale_pitch(&self, pitch: i32) -> i32 {
        let clamped = pitch.clamp(0, 127);
        let Ok(tonal) = self.tonal.lock() else {
            return clamped;
        };
        for distance in 0..=12 {
            let lower = clamped - distance;
            if lower >= 0 && tonal.is_note_in_scale(lower) {
                return lower;
            }
            if distance > 0 {
                let upper = clamped + distance;
                if upper <= 127 && tonal.is_note_in_scale(upper) {
                    return upper;
                }
            }
        }
        clamped
    }

    /// Current project root, already normalized into `0..=11`.
    pub fn tonal_root(&self) -> i32 {
        self.tonal.lock().map_or(0, |tonal| tonal.root_note)
    }

    /// Current scale as the same `0..=10` index the setter accepts.
    pub fn tonal_scale_type(&self) -> u32 {
        self.tonal.lock().map_or(0, |tonal| match tonal.scale_type {
            crate::tonal_sync::ScaleTypeRust::Major => 0,
            crate::tonal_sync::ScaleTypeRust::Minor => 1,
            crate::tonal_sync::ScaleTypeRust::HarmonicMinor => 2,
            crate::tonal_sync::ScaleTypeRust::MelodicMinor => 3,
            crate::tonal_sync::ScaleTypeRust::Dorian => 4,
            crate::tonal_sync::ScaleTypeRust::Phrygian => 5,
            crate::tonal_sync::ScaleTypeRust::Lydian => 6,
            crate::tonal_sync::ScaleTypeRust::Mixolydian => 7,
            crate::tonal_sync::ScaleTypeRust::Aeolian => 8,
            crate::tonal_sync::ScaleTypeRust::Locrian => 9,
            crate::tonal_sync::ScaleTypeRust::PentatonicMajor => 10,
            crate::tonal_sync::ScaleTypeRust::PentatonicMinor => 11,
        })
    }

    pub fn generate_chord_notes(&self, root: i32, octave: i32, quality: u32) -> Vec<u8> {
        let quality = match quality {
            0 => crate::tonal::ChordQuality::Major,
            1 => crate::tonal::ChordQuality::Minor,
            2 => crate::tonal::ChordQuality::Diminished,
            3 => crate::tonal::ChordQuality::Dominant7,
            4 => crate::tonal::ChordQuality::Major7,
            5 => crate::tonal::ChordQuality::Minor7,
            _ => return Vec::new(),
        };
        crate::tonal::chord_notes(root, octave, quality)
    }

    pub fn suggest_next_chords(&self, last_chord_name: &str) -> Vec<String> {
        crate::harmonic::HarmonicOrchestrator::default().suggest_next_chords(last_chord_name)
    }

    pub fn generate_arpeggio(
        &self,
        pitches: Vec<u8>,
        velocities: Vec<u8>,
        pattern: u32,
        octaves: u32,
        steps: u32,
    ) -> Vec<(u8, u8)> {
        if pitches.is_empty() || pitches.len() != velocities.len() || steps == 0 {
            return Vec::new();
        }
        let pattern = match pattern {
            0 => crate::arpeggio::ArpPattern::Up,
            1 => crate::arpeggio::ArpPattern::Down,
            2 => crate::arpeggio::ArpPattern::UpDown,
            3 => crate::arpeggio::ArpPattern::Random,
            _ => return Vec::new(),
        };
        let mut arp = crate::arpeggio::ArpeggioOrchestrator::new();
        arp.pattern = pattern;
        arp.octaves = octaves.clamp(1, 4);
        arp.update_notes(
            pitches
                .into_iter()
                .zip(velocities)
                .map(|(pitch, velocity)| crate::arpeggio::HeldNote { pitch, velocity })
                .collect(),
        );
        (0..steps).filter_map(|_| arp.get_next_note()).collect()
    }

    pub fn place_arpeggio(
        &self,
        track_id: u32,
        start_sample: u64,
        step_samples: u64,
        gate_samples: u64,
        pitches: Vec<u8>,
        velocities: Vec<u8>,
        pattern: u32,
        octaves: u32,
        steps: u32,
    ) -> usize {
        if step_samples == 0 || gate_samples == 0 || gate_samples > step_samples {
            return 0;
        }
        let generated = self.generate_arpeggio(pitches, velocities, pattern, octaves, steps);
        if generated.is_empty() {
            return 0;
        }
        let published = self.mutate_midi_note_contracts(true, |notes| {
            for (index, (pitch, velocity)) in generated.iter().enumerate() {
                let position =
                    start_sample.saturating_add(step_samples.saturating_mul(index as u64));
                upsert_generated_midi_note(
                    notes,
                    crate::project_contracts::MidiNoteContract {
                        region_id: 0,
                        midi_channel: 0,
                        articulation: 0,
                        track_id,
                        pitch: *pitch,
                        velocity: *velocity,
                        start_sample: position,
                        length_samples: gate_samples,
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
                    },
                );
            }
            true
        });
        if published {
            generated.len()
        } else {
            0
        }
    }

    /// Places a generated chord voicing into the canonical piano-roll model.
    pub fn place_generated_chord(
        &self,
        track_id: u32,
        start_sample: u64,
        length_samples: u64,
        velocity: u8,
        root: i32,
        octave: i32,
        quality: u32,
    ) -> usize {
        if velocity == 0 || length_samples == 0 {
            return 0;
        }
        let pitches = self.generate_chord_notes(root, octave, quality);
        if pitches.is_empty() {
            return 0;
        }
        let published = self.mutate_midi_note_contracts(true, |notes| {
            for pitch in &pitches {
                upsert_generated_midi_note(
                    notes,
                    crate::project_contracts::MidiNoteContract {
                        region_id: 0,
                        midi_channel: 0,
                        articulation: 0,
                        track_id,
                        pitch: *pitch,
                        velocity,
                        start_sample,
                        length_samples,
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
                    },
                );
            }
            true
        });
        if published {
            pitches.len()
        } else {
            0
        }
    }

    pub fn drum_lane_label(&self, pitch: u8) -> String {
        // Batch 602: custom overrides win over the GM table.
        if let Ok(names) = self.drum_lane_names.lock() {
            if let Some(lane) = names.iter().find(|lane| lane.pitch == pitch) {
                return lane.name.clone();
            }
        }
        crate::piano_roll_editor::drum_lane_label(pitch).to_owned()
    }
    pub fn get_fft_bands(&self) -> Vec<f32> {
        self.get_spectral_data_v()
    }
    pub fn get_synesthesia_colors(&self) -> Vec<f32> {
        let Some(engine) = self.engine_opt() else {
            return Vec::new();
        };
        let spectrum = crate::engine_analysis_reads::spectrum(crate::get_unified_engine(engine));
        crate::analysis_synesthesia_colors(&spectrum)
            .into_iter()
            .collect()
    }
    pub fn get_motion_energy(&self) -> f32 {
        let Some(engine) = self.engine_opt() else {
            return 0.0;
        };
        let spectrum = crate::engine_analysis_reads::spectrum(crate::get_unified_engine(engine));
        crate::analysis_motion_energy(&spectrum)
    }
    pub fn get_spectral_partials_v(&self) -> Vec<f32> {
        let Some(engine) = self.engine_opt() else {
            return Vec::new();
        };
        let spectrum = crate::engine_analysis_reads::spectrum(crate::get_unified_engine(engine));
        crate::analysis_partials(&spectrum).into_iter().collect()
    }
    pub fn get_video_frame(&self) -> Vec<u8> {
        crate::video_system::video_service().frame_packet()
    }

    pub fn get_video_frame_revision(&self) -> u64 {
        crate::video_system::video_service().frame_revision()
    }

    pub fn request_video_frame(&self, seconds: f64) -> bool {
        crate::video_system::video_service().request_frame(seconds)
    }

    pub fn load_video(&self, path: &str) -> bool {
        crate::video_system::video_service().load_video(path)
    }

    /// Maps a timeline position to the video clip covering it on a
    /// Video track (layout regions carry start/len in project samples
    /// and a source offset in source samples; warp is carried by the
    /// source/timeline span ratio).
    pub fn video_clip_at_json(&self, seconds: f64) -> String {
        if !seconds.is_finite() || seconds < 0.0 {
            return serde_json::json!({"ok": false, "code": "invalid_video_request"}).to_string();
        }
        let sample_rate = self.get_sample_rate();
        if !sample_rate.is_finite() || sample_rate <= 0.0 {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        }
        let layout: serde_json::Value =
            serde_json::from_str(&self.get_project_layout_json()).unwrap_or_default();
        let Some(tracks) = layout.as_array() else {
            return serde_json::json!({"ok": false, "code": "no_video_clip_at_position"})
                .to_string();
        };
        let position = seconds * sample_rate;
        for track in tracks {
            if track.get("type").and_then(serde_json::Value::as_str) != Some("Video") {
                continue;
            }
            let Some(regions) = track.get("regions").and_then(serde_json::Value::as_array) else {
                continue;
            };
            for region in regions {
                let start = region.get("start").and_then(serde_json::Value::as_f64);
                let len = region.get("len").and_then(serde_json::Value::as_f64);
                let (Some(start), Some(len)) = (start, len) else {
                    continue;
                };
                if position < start || position >= start + len {
                    continue;
                }
                let source_rate = region
                    .get("source_sample_rate")
                    .and_then(serde_json::Value::as_f64)
                    .filter(|rate| *rate > 0.0)
                    .unwrap_or(sample_rate);
                let source_offset = region
                    .get("source_offset")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0);
                // Timeline span is in project-rate samples; the source
                // offset is in source-rate samples — convert each in
                // its own domain. The span ratio carries warp: a
                // warped region's timeline length differs from its
                // source span, so local time advances by that ratio.
                let source_length = region
                    .get("source_length")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0);
                let source_span = if source_length > 0.0 && source_rate > 0.0 {
                    source_length / source_rate
                } else {
                    len / sample_rate
                };
                let timeline_span = len / sample_rate;
                let warp_factor = if timeline_span > 0.0 {
                    source_span / timeline_span
                } else {
                    1.0
                };
                let clip_seconds =
                    source_offset / source_rate + (position - start) / sample_rate * warp_factor;
                return serde_json::json!({
                    "ok": true,
                    "operation": "video_clip_at",
                    "track_id": track.get("id").and_then(serde_json::Value::as_u64).unwrap_or(0),
                    "region_id": region.get("id").and_then(serde_json::Value::as_u64).unwrap_or(0),
                    "path": region.get("path").and_then(serde_json::Value::as_str).unwrap_or(""),
                    "clip_seconds": clip_seconds,
                    "timeline_seconds": seconds,
                })
                .to_string();
            }
        }
        serde_json::json!({"ok": false, "code": "no_video_clip_at_position"}).to_string()
    }

    /// Syncs the preview service to the clip covering a timeline
    /// position: loads the clip's asset when it changed and requests
    /// the frame at clip-local time.
    pub fn sync_video_preview_json(&self, seconds: f64) -> String {
        let clip: serde_json::Value =
            serde_json::from_str(&self.video_clip_at_json(seconds)).unwrap_or_default();
        if clip.get("ok") != Some(&serde_json::Value::Bool(true)) {
            return clip.to_string();
        }
        let path = clip
            .get("path")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string();
        let clip_seconds = clip
            .get("clip_seconds")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0);
        let service = crate::video_system::video_service();
        let mut loaded = false;
        if service.current_path().as_deref() != Some(path.as_str()) {
            loaded = self.load_video(&path);
        }
        let frame_requested = self.request_video_frame(clip_seconds);
        serde_json::json!({
            "ok": true,
            "operation": "sync_video_preview",
            "track_id": clip.get("track_id").cloned().unwrap_or_default(),
            "region_id": clip.get("region_id").cloned().unwrap_or_default(),
            "path": path,
            "clip_seconds": clip_seconds,
            "loaded": loaded,
            "frame_requested": frame_requested,
        })
        .to_string()
    }

    /// Adds a video clip region to a Video track without decoding it
    /// as audio: geometry comes from the caller's duration, the
    /// region carries no audio buffer, and preview sync maps later
    /// playhead positions into clip-local time.
    pub fn add_video_region_json(
        &self,
        tid: u32,
        path: &str,
        start_seconds: f64,
        duration_seconds: f64,
    ) -> String {
        if tid == 0
            || path.is_empty()
            || path.contains('\0')
            || !start_seconds.is_finite()
            || start_seconds < 0.0
            || !duration_seconds.is_finite()
            || duration_seconds <= 0.0
        {
            return serde_json::json!({"ok": false, "code": "invalid_video_request"}).to_string();
        }
        if !std::path::Path::new(path).is_file() {
            return serde_json::json!({"ok": false, "code": "video_source_not_found"}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let layout: serde_json::Value =
            serde_json::from_str(&self.get_project_layout_json()).unwrap_or_default();
        let track = layout.as_array().and_then(|tracks| {
            tracks.iter().find(|track| {
                track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(tid))
            })
        });
        let Some(track) = track else {
            return serde_json::json!({"ok": false, "code": "track_not_found"}).to_string();
        };
        if track.get("type").and_then(serde_json::Value::as_str) != Some("Video") {
            return serde_json::json!({"ok": false, "code": "not_video_track"}).to_string();
        }
        let rate = self.get_sample_rate();
        if !rate.is_finite() || rate <= 0.0 {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        }
        let start_sample = (start_seconds * rate) as u64;
        let timeline_length = (duration_seconds * rate).ceil() as u64;
        if timeline_length == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_video_request"}).to_string();
        }
        let host = crate::audio_engine_delegate_ext::host(engine);
        let region_id = crate::region_jobs::add_video_region(
            host,
            tid,
            path.as_bytes(),
            start_sample,
            rate,
            timeline_length,
            timeline_length,
        );
        let Some(region_id) = region_id else {
            return serde_json::json!({"ok": false, "code": "video_region_add_rejected"})
                .to_string();
        };
        serde_json::json!({
            "ok": true,
            "operation": "add_video_region",
            "track_id": tid,
            "region_id": region_id,
            "path": path,
            "start_seconds": start_seconds,
            "duration_seconds": duration_seconds,
        })
        .to_string()
    }

    pub fn get_song_structure_json(&self) -> String {
        let Some(engine) = self.engine_opt() else {
            return String::new();
        };
        crate::engine_analysis_reads::song_structure_json(engine, crate::get_unified_engine(engine))
    }

    pub fn get_ai_advice(&self) -> Vec<String> {
        let mut results = Vec::new();
        let Some(engine) = self.engine_opt() else {
            return results;
        };
        let meter =
            crate::engine_analysis_reads::master_meter_data(crate::get_unified_engine(engine));
        results.push(crate::analysis_creative_advice(
            meter.true_peak_l,
            meter.true_peak_r,
            meter.correlation,
        ));
        results.push(crate::analysis_arrangement_advice(0));
        results
    }

    // --- COMPATIBILITY PASS-THROUGHS FOR UI ---
    pub fn get_mixer_levels_v(&self) -> Vec<f32> {
        let Some(engine) = self.engine_opt() else {
            return Vec::new();
        };
        let core = crate::get_unified_engine(engine);
        let l = crate::engine_analysis_reads::track_peaks_l(core);
        let r = crate::engine_analysis_reads::track_peaks_r(core);
        let count = l.len().min(r.len());
        let mut result = Vec::with_capacity(count * 2);
        for i in 0..count {
            result.push(l[i]);
            result.push(r[i]);
        }
        result
    }
    pub fn get_spectral_data_v(&self) -> Vec<f32> {
        let Some(engine) = self.engine_opt() else {
            return Vec::new();
        };
        let spectrum = crate::engine_analysis_reads::spectrum(crate::get_unified_engine(engine));
        crate::analysis_spectral_display(&spectrum, engine.get_sample_rate())
            .into_iter()
            .collect()
    }
    pub fn get_master_loudness(&self) -> LoudnessData {
        let Some(engine) = self.engine_opt() else {
            return LoudnessData::default();
        };
        let v = crate::engine_analysis_reads::master_meter_data(crate::get_unified_engine(engine));
        LoudnessData {
            integrated: v.integrated,
            short_term: v.short_term,
            true_peak_l: v.true_peak_l,
            true_peak_r: v.true_peak_r,
            correlation: v.correlation,
        }
    }
    pub fn get_intelligence_dashboard_json(&self) -> String {
        let Some(engine) = self.engine_opt() else {
            return String::new();
        };
        crate::engine_analysis_reads::intelligence_dashboard_json(crate::get_unified_engine(engine))
    }
    pub fn get_clashing_frequencies(&self) -> Vec<ClashData> {
        let Some(engine) = self.engine_opt() else {
            return Vec::new();
        };
        let meter =
            crate::engine_analysis_reads::master_meter_data(crate::get_unified_engine(engine));
        let encoded = crate::analysis_spectral_clashes(
            meter.true_peak_l,
            meter.true_peak_r,
            meter.correlation,
        );
        let mut result = Vec::new();
        for chunk in encoded.chunks(2) {
            if chunk.len() == 2 {
                result.push(ClashData {
                    frequency: chunk[0],
                    severity: chunk[1],
                });
            }
        }
        result
    }
}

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
