use crate::mpe::{
    convert_midi_expression_with_setup, IncomingExpressionEvent, IncomingExpressionKind,
    NoteExpressionMidiSetup, NoteExpressionNote, NoteExpressionParameter, NoteExpressionPoint,
};
use crate::project_contracts::{ClipControllerEventContract, ClipControllerKind};

/// A note-expression curve parameter the project stores: the three MPE
/// parameters (pitch, pressure, timbre) or a MIDI controller `0..=127`.
fn note_expression_parameter_valid(parameter: NoteExpressionParameter) -> bool {
    match parameter {
        NoteExpressionParameter::Pitch
        | NoteExpressionParameter::Pressure
        | NoteExpressionParameter::Timbre => true,
        NoteExpressionParameter::Controller(controller) => controller < 128,
    }
}

/// The JSON tag of one curve parameter (`"pitch"`, `"pressure"`,
/// `"timbre"` or `"controller:N"`).
fn note_expression_parameter_tag(parameter: NoteExpressionParameter) -> String {
    match parameter {
        NoteExpressionParameter::Pitch => "pitch".to_owned(),
        NoteExpressionParameter::Pressure => "pressure".to_owned(),
        NoteExpressionParameter::Timbre => "timbre".to_owned(),
        NoteExpressionParameter::Controller(controller) => format!("controller:{controller}"),
    }
}

impl HirariCore {
    /// Sets one per-note expression curve (Pitch, Pressure, Timbre or a
    /// MIDI controller `0..=127`) on the note at `start_sample` with
    /// `pitch` on `track_id`. Points are offsets from the note start in
    /// samples, inside the note, with normalized `-1.0..=1.0` values and
    /// strictly increasing offsets. An empty curve removes the parameter;
    /// other parameters stay. One undo step; a refusal leaves every note
    /// untouched. Playback ignores note expression in v1 (declared):
    /// it is project authorship that round-trips with save and reload.
    pub fn set_midi_note_expression(
        &self,
        track_id: u32,
        start_sample: u64,
        pitch: u8,
        parameter: NoteExpressionParameter,
        points: Vec<NoteExpressionPoint>,
    ) -> bool {
        if track_id == 0 || pitch > 127 || !note_expression_parameter_valid(parameter) {
            return false;
        }
        self.mutate_midi_note_contracts(true, |notes| {
            let Some(note) = notes.iter_mut().find(|note| {
                note.track_id == track_id
                    && note.start_sample == start_sample
                    && note.pitch == pitch
            }) else {
                return false;
            };
            if !points.is_empty()
                && (points.len() > 1_000_000
                    || points.iter().any(|point| {
                        !point.value.is_finite()
                            || !(-1.0..=1.0).contains(&point.value)
                            || point.offset_samples > note.length_samples
                    })
                    || !points
                        .windows(2)
                        .all(|pair| pair[0].offset_samples < pair[1].offset_samples))
            {
                return false;
            }
            let Some(index) = note
                .note_expression
                .iter()
                .position(|(existing, _)| *existing == parameter)
            else {
                if points.is_empty() {
                    return false;
                }
                if note.note_expression.len() >= 256 {
                    return false;
                }
                note.note_expression.push((parameter, points));
                note.note_expression
                    .sort_by(|left, right| left.0.cmp(&right.0));
                return true;
            };
            if points.is_empty() {
                note.note_expression.remove(index);
            } else if note.note_expression[index].1 == points {
                return false;
            } else {
                note.note_expression[index].1 = points;
            }
            true
        })
    }

    /// Removes every expression curve from the note at `start_sample`
    /// with `pitch` on `track_id` as one undo step.
    pub fn clear_midi_note_expression(&self, track_id: u32, start_sample: u64, pitch: u8) -> bool {
        self.mutate_midi_note_contracts(true, |notes| {
            let Some(note) = notes.iter_mut().find(|note| {
                note.track_id == track_id
                    && note.start_sample == start_sample
                    && note.pitch == pitch
            }) else {
                return false;
            };
            if note.note_expression.is_empty() {
                return false;
            }
            note.note_expression.clear();
            true
        })
    }

    /// The note's expression curves as JSON, one entry per parameter in
    /// parameter order: `[{"parameter":"pitch","points":[{"offset_samples":
    /// 0,"value":0.5}]}]` (`"controller:N"` for a MIDI controller curve).
    /// A missing note or a note without curves reads as `[]`.
    pub fn midi_note_expression_json(&self, track_id: u32, start_sample: u64, pitch: u8) -> String {
        let curves = self
            .scheduled_midi_notes
            .lock()
            .ok()
            .and_then(|notes| {
                notes
                    .iter()
                    .find(|note| {
                        note.track_id == track_id
                            && note.start_sample == start_sample
                            && note.pitch == pitch
                    })
                    .map(|note| note.note_expression.clone())
            })
            .unwrap_or_default();
        let curves: Vec<serde_json::Value> = curves
            .iter()
            .map(|(parameter, points)| {
                let points: Vec<serde_json::Value> = points
                    .iter()
                    .map(|point| {
                        serde_json::json!({
                            "offset_samples": point.offset_samples,
                            "value": point.value,
                        })
                    })
                    .collect();
                serde_json::json!({
                    "parameter": note_expression_parameter_tag(*parameter),
                    "points": points,
                })
            })
            .collect();
        serde_json::to_string(&curves).unwrap_or_else(|_| "[]".to_owned())
    }
}

fn note_expression_conversion_error(code: &str, track_id: u32) -> String {
    serde_json::json!({
        "ok": false,
        "code": code,
        "track_id": track_id,
    })
    .to_string()
}

impl HirariCore {
    /// Converts this track's clip controller lanes (pitch bend and CC, in
    /// any region) into per-note expression curves on its notes, following
    /// the Note Expression MIDI setup (Cubase's convert MIDI controllers to
    /// note expression): pitch bend becomes the Pitch curve and each
    /// enabled controller becomes its own controller curve. Clip controller
    /// lanes carry no aftertouch, poly pressure or channel, so they reach
    /// every channel the track's notes use. Events that no note covers, or
    /// a controller the setup does not enable, stay in the ordinary lane
    /// and count as remaining. Existing curves are preserved and the whole
    /// conversion is one undo step. An empty `setup_json` uses the Cubase
    /// default setup.
    pub fn convert_midi_controllers_to_note_expression_json(
        &self,
        track_id: u32,
        setup_json: &str,
    ) -> String {
        let setup = if setup_json.trim().is_empty() {
            NoteExpressionMidiSetup::cubase_default()
        } else {
            match serde_json::from_str::<NoteExpressionMidiSetup>(setup_json) {
                Ok(setup) => setup,
                Err(_) => return note_expression_conversion_error("invalid_setup", track_id),
            }
        };
        if track_id == 0 {
            return note_expression_conversion_error("invalid_track", track_id);
        }
        if !setup.validate() {
            return note_expression_conversion_error("invalid_setup", track_id);
        }
        let controller_events: Vec<ClipControllerEventContract> = self
            .clip_controller_events
            .lock()
            .map(|current| {
                current
                    .iter()
                    .filter(|event| event.track_id == track_id)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let mut summary: Option<(usize, usize, usize)> = None;
        self.mutate_midi_note_contracts(true, |notes| {
            // Notes are identified by their 1-based position in the full
            // list, so the writeback lands on the same vector the closure
            // was handed.
            let mut converted_notes = Vec::new();
            let mut note_indices = Vec::new();
            let mut note_channels = std::collections::BTreeMap::new();
            let mut channels = Vec::new();
            for (index, note) in notes.iter().enumerate() {
                if note.track_id != track_id {
                    continue;
                }
                let id = index as u64 + 1;
                let channel = note.midi_channel.min(15);
                note_channels.insert(id, channel);
                channels.push(channel);
                converted_notes.push(NoteExpressionNote {
                    id,
                    pitch: note.pitch,
                    start_sample: note.start_sample,
                    length_samples: note.length_samples,
                    release_samples: 0,
                    curves: note.note_expression.iter().cloned().collect(),
                });
                note_indices.push(index);
            }
            channels.sort_unstable();
            channels.dedup();
            if converted_notes.is_empty() || controller_events.is_empty() {
                summary = Some((0, controller_events.len(), 0));
                return false;
            }
            let mut converted_events = 0usize;
            let mut converted_points = 0usize;
            for event in &controller_events {
                let kind = match event.kind {
                    ClipControllerKind::PitchBend => IncomingExpressionKind::PitchBend {
                        value: event.value.clamp(-8192, 8191) as i16,
                    },
                    ClipControllerKind::Cc { number } => IncomingExpressionKind::ControlChange {
                        controller: number,
                        value: event.value.clamp(0, 127) as u8,
                    },
                };
                let events: Vec<IncomingExpressionEvent> = channels
                    .iter()
                    .map(|channel| IncomingExpressionEvent {
                        sample: event.sample,
                        channel: *channel,
                        kind,
                    })
                    .collect();
                let result = convert_midi_expression_with_setup(
                    &mut converted_notes,
                    &note_channels,
                    &events,
                    &setup,
                );
                if result.converted_points > 0 {
                    converted_events += 1;
                    converted_points += result.converted_points;
                }
            }
            let mut updated_notes = 0usize;
            for (position, index) in note_indices.iter().enumerate() {
                let expression: Vec<(NoteExpressionParameter, Vec<NoteExpressionPoint>)> =
                    converted_notes[position]
                        .curves
                        .iter()
                        .map(|(parameter, points)| (*parameter, points.clone()))
                        .collect();
                if expression != notes[*index].note_expression {
                    notes[*index].note_expression = expression;
                    updated_notes += 1;
                }
            }
            summary = Some((
                converted_points,
                controller_events.len().saturating_sub(converted_events),
                updated_notes,
            ));
            updated_notes > 0
        });
        let Some((converted_points, remaining_events, updated_notes)) = summary else {
            return note_expression_conversion_error("state_unavailable", track_id);
        };
        serde_json::json!({
            "ok": true,
            "track_id": track_id,
            "converted_points": converted_points,
            "remaining_events": remaining_events,
            "updated_notes": updated_notes,
        })
        .to_string()
    }
}

impl HirariCore {
    /// Renders the track's per-note expression curves back into clip
    /// controller lanes (the reverse of the convert command): Pitch becomes
    /// the pitch-bend lane, Controller(n) and Timbre (CC 74) become CC
    /// lanes, and Pressure has no clip controller lane in this model, so
    /// it is counted as unmapped. Points land at
    /// `start_sample + offset_samples` (clamped to the note end), pitch
    /// bend scaled to -8192..=8191 and CC values to 0..=127. Existing
    /// lane points are kept and a rendered point at the same sample
    /// wins. Lane replacement is not undo-recorded and the note curves
    /// stay (declared).
    pub fn render_midi_note_expression_to_controller_lanes_json(&self, track_id: u32) -> String {
        if track_id == 0 {
            return note_expression_conversion_error("invalid_track", track_id);
        }
        let notes: Vec<MidiNoteContract> = self
            .scheduled_midi_notes
            .lock()
            .map(|notes| {
                notes
                    .iter()
                    .filter(|note| note.track_id == track_id)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let mut generated: std::collections::BTreeMap<
            (u32, ClipControllerKind),
            std::collections::BTreeMap<u64, ClipControllerEventContract>,
        > = std::collections::BTreeMap::new();
        let mut unmapped_curves = 0usize;
        for note in &notes {
            for (parameter, points) in &note.note_expression {
                let kind = match parameter {
                    NoteExpressionParameter::Pitch => ClipControllerKind::PitchBend,
                    NoteExpressionParameter::Timbre => ClipControllerKind::Cc { number: 74 },
                    NoteExpressionParameter::Controller(controller) if *controller < 128 => {
                        ClipControllerKind::Cc {
                            number: *controller,
                        }
                    }
                    NoteExpressionParameter::Pressure | NoteExpressionParameter::Controller(_) => {
                        unmapped_curves += 1;
                        continue;
                    }
                };
                let lane = generated.entry((note.region_id, kind)).or_default();
                for point in points {
                    let sample = note
                        .start_sample
                        .saturating_add(point.offset_samples)
                        .min(note.start_sample.saturating_add(note.length_samples));
                    let value = match kind {
                        ClipControllerKind::PitchBend => {
                            (point.value * 8192.0).round().clamp(-8192.0, 8191.0) as i32
                        }
                        ClipControllerKind::Cc { .. } => {
                            ((point.value + 1.0) * 63.5).round().clamp(0.0, 127.0) as i32
                        }
                    };
                    lane.insert(
                        sample,
                        ClipControllerEventContract {
                            track_id,
                            region_id: note.region_id,
                            kind,
                            sample,
                            value,
                        },
                    );
                }
            }
        }
        let mut converted_points = 0usize;
        let mut lanes_written = 0usize;
        for ((region_id, kind), points) in generated {
            let point_count = points.len();
            let mut merged: std::collections::BTreeMap<u64, ClipControllerEventContract> = self
                .clip_controller_events_lane(track_id, region_id, kind)
                .into_iter()
                .map(|event| (event.sample, event))
                .collect();
            merged.extend(points);
            let events: Vec<ClipControllerEventContract> = merged.into_values().collect();
            if self.set_clip_controller_events(track_id, region_id, kind, events) {
                lanes_written += 1;
                converted_points += point_count;
            }
        }
        serde_json::json!({
            "ok": true,
            "track_id": track_id,
            "converted_points": converted_points,
            "lanes_written": lanes_written,
            "unmapped_curves": unmapped_curves,
        })
        .to_string()
    }
}

impl HirariCore {
    /// Copies per-note expression curves from one note to other notes on
    /// the same track, as Cubase's copy/paste of note expression does it:
    /// with `parameter == None` every curve of the source replaces the
    /// target's curves; with `Some(parameter)` only that parameter is
    /// copied. Points beyond a shorter target note are dropped (a curve
    /// that empties is removed from the target). One undo step; returns
    /// the number of notes whose curves changed, 0 on refusal.
    pub fn copy_midi_note_expression(
        &self,
        track_id: u32,
        source_start: u64,
        source_pitch: u8,
        targets: Vec<(u64, u8)>,
        parameter: Option<NoteExpressionParameter>,
    ) -> usize {
        if track_id == 0
            || source_pitch > 127
            || targets.is_empty()
            || targets.len() > 1_000_000
            || targets.iter().any(|(_, pitch)| *pitch > 127)
            || parameter.is_some_and(|parameter| !note_expression_parameter_valid(parameter))
        {
            return 0;
        }
        let targets: std::collections::BTreeSet<(u64, u8)> = targets
            .into_iter()
            .filter(|(_, pitch)| *pitch <= 127)
            .collect();
        let mut copied = 0usize;
        self.mutate_midi_note_contracts(true, |notes| {
            let Some(source) = notes
                .iter()
                .find(|note| {
                    note.track_id == track_id
                        && note.start_sample == source_start
                        && note.pitch == source_pitch
                })
                .map(|note| note.note_expression.clone())
            else {
                return false;
            };
            let curves: Vec<(NoteExpressionParameter, Vec<NoteExpressionPoint>)> = source
                .into_iter()
                .filter(|(source_parameter, _)| {
                    parameter.is_none_or(|parameter| parameter == *source_parameter)
                })
                .collect();
            if curves.is_empty() {
                return false;
            }
            for note in notes.iter_mut() {
                if note.track_id != track_id
                    || !targets.contains(&(note.start_sample, note.pitch))
                    || (note.start_sample == source_start && note.pitch == source_pitch)
                {
                    continue;
                }
                let truncated: Vec<(NoteExpressionParameter, Vec<NoteExpressionPoint>)> = curves
                    .iter()
                    .filter_map(|(source_parameter, points)| {
                        let kept: Vec<NoteExpressionPoint> = points
                            .iter()
                            .copied()
                            .take_while(|point| point.offset_samples <= note.length_samples)
                            .collect();
                        (!kept.is_empty()).then_some((*source_parameter, kept))
                    })
                    .collect();
                let next: Vec<(NoteExpressionParameter, Vec<NoteExpressionPoint>)> = match parameter
                {
                    None => truncated,
                    Some(parameter) => {
                        let mut expression: Vec<_> = note
                            .note_expression
                            .iter()
                            .filter(|(existing, _)| *existing != parameter)
                            .cloned()
                            .collect();
                        if let Some(curve) = truncated
                            .into_iter()
                            .find(|(source, _)| *source == parameter)
                        {
                            expression.push(curve);
                        }
                        expression.sort_by(|left, right| left.0.cmp(&right.0));
                        expression
                    }
                };
                if next != note.note_expression {
                    note.note_expression = next;
                    copied += 1;
                }
            }
            copied > 0
        });
        copied
    }
}

impl HirariCore {
    /// Upserts one point on a per-note expression curve (the point edit a
    /// curve drag makes in Cubase): `offset_samples` is from the note start
    /// and must stay inside the note, `value` is normalized -1.0..=1.0. An
    /// existing point at the same offset is replaced; otherwise the point is
    /// inserted in offset order, and a missing curve is created in parameter
    /// order. One undo step; a refusal leaves every note untouched.
    pub fn set_midi_note_expression_point(
        &self,
        track_id: u32,
        start_sample: u64,
        pitch: u8,
        parameter: NoteExpressionParameter,
        offset_samples: u64,
        value: f32,
    ) -> bool {
        if track_id == 0
            || pitch > 127
            || !note_expression_parameter_valid(parameter)
            || !value.is_finite()
            || !(-1.0..=1.0).contains(&value)
        {
            return false;
        }
        self.mutate_midi_note_contracts(true, |notes| {
            let Some(note) = notes.iter_mut().find(|note| {
                note.track_id == track_id
                    && note.start_sample == start_sample
                    && note.pitch == pitch
            }) else {
                return false;
            };
            if offset_samples > note.length_samples {
                return false;
            }
            let point = NoteExpressionPoint {
                offset_samples,
                value,
            };
            match note
                .note_expression
                .iter_mut()
                .find(|(existing, _)| *existing == parameter)
            {
                Some((_, points)) => {
                    match points
                        .binary_search_by(|existing| existing.offset_samples.cmp(&offset_samples))
                    {
                        Ok(index) => {
                            if points[index] == point {
                                return false;
                            }
                            points[index] = point;
                        }
                        Err(index) => {
                            if points.len() >= 1_000_000 {
                                return false;
                            }
                            points.insert(index, point);
                        }
                    }
                }
                None => {
                    if note.note_expression.len() >= 256 {
                        return false;
                    }
                    note.note_expression.push((parameter, vec![point]));
                    note.note_expression
                        .sort_by(|left, right| left.0.cmp(&right.0));
                }
            }
            true
        })
    }
}

impl HirariCore {
    /// Diagnostic: the published playback expression messages in one block
    /// (time order), read back from the engine's expression store.
    pub(crate) fn midi_expression_playback_events(
        &self,
        from_sample: u64,
        frames: u32,
    ) -> Vec<crate::midi_expression_playback::PlaybackExpression> {
        use crate::midi_expression_playback::PlaybackExpression;
        let Some(engine) = self.engine_opt() else {
            return Vec::new();
        };
        let store = crate::get_unified_engine(engine).midi_expression_store();
        let mut events = vec![PlaybackExpression::default(); 64];
        let count = unsafe {
            crate::midi_expression_playback::hirari_midi_expression_store_schedule_block(
                store as *const std::ffi::c_void,
                from_sample,
                frames,
                events.as_mut_ptr(),
                events.len(),
            )
        };
        events.truncate(count);
        events
    }
}

impl HirariCore {
    /// Removes one point at `offset_samples` from the note's curve for
    /// `parameter` (the point erase a right-click makes in the lane).
    /// Removing the last point removes the curve; other parameters and
    /// other notes stay. One undo step; a refusal (no note, no curve, no
    /// point at exactly that offset, invalid parameter) writes nothing.
    pub fn remove_midi_note_expression_point(
        &self,
        track_id: u32,
        start_sample: u64,
        pitch: u8,
        parameter: NoteExpressionParameter,
        offset_samples: u64,
    ) -> bool {
        if track_id == 0 || pitch > 127 || !note_expression_parameter_valid(parameter) {
            return false;
        }
        self.mutate_midi_note_contracts(true, |notes| {
            let Some(note) = notes.iter_mut().find(|note| {
                note.track_id == track_id
                    && note.start_sample == start_sample
                    && note.pitch == pitch
            }) else {
                return false;
            };
            let Some(index) = note
                .note_expression
                .iter()
                .position(|(existing, _)| *existing == parameter)
            else {
                return false;
            };
            let Some(point) = note.note_expression[index]
                .1
                .iter()
                .position(|point| point.offset_samples == offset_samples)
            else {
                return false;
            };
            note.note_expression[index].1.remove(point);
            if note.note_expression[index].1.is_empty() {
                note.note_expression.remove(index);
            }
            true
        })
    }
}
