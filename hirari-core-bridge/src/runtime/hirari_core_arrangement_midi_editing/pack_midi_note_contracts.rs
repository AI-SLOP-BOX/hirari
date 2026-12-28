use crate::midi_note_edit::MidiNoteUpsertResult;

fn pack_midi_note_contracts(notes: &[MidiNoteContract]) -> Vec<u64> {
    pack_midi_note_contracts_filtered(notes, None)
}

/// Whether a lane-tagged note is audible under the current comp
/// (batch 421, MIDI comp step 2): untagged and region-owned notes
/// always play. A tagged lane note (`region_id == 0`) is muted only
/// when a comp segment covering its start selects a DIFFERENT lane
/// take on the same track; with no covering lane segment every pass
/// plays (the folded-lane behavior, unchanged until segments exist).
fn midi_note_audible_under_comp(
    note: &MidiNoteContract,
    comp: &crate::comping::CompingOrchestrator,
) -> bool {
    if note.take_id == 0 || note.region_id != 0 {
        return true;
    }
    comp.current_comp
        .iter()
        .filter(|segment| {
            segment.start <= note.start_sample
                && note.start_sample < segment.start.saturating_add(segment.len)
        })
        .find_map(|segment| {
            comp.takes
                .iter()
                .find(|take| take.id == segment.take_id)
                .filter(|take| {
                    take.lane
                        && take
                            .regions
                            .first()
                            .is_some_and(|region| region.track_id == note.track_id)
                })
        })
        .is_none_or(|take| take.id == note.take_id)
}

/// Playback strikes for one contract (batch 471 repeat_count
/// evaluation): a note with repeat_count N plays as N strikes
/// evenly dividing its length (strike k spans the k-th equal
/// slice via boundary flooring, so lengths sum exactly and each
/// is >= 1 sample when the count fits). The count clamps to
/// 1..=64 and to the note length in samples; repeat 1 is the
/// identity. Returns `(start, length)` per strike.
fn midi_note_playback_strikes(note: &MidiNoteContract) -> Vec<(u64, u64)> {
    let count = u64::from(note.repeat_count.clamp(1, 64).min(u16::MAX))
        .min(note.length_samples.max(1));
    if count <= 1 {
        return vec![(note.start_sample, note.length_samples)];
    }
    let length = note.length_samples;
    (0..count)
        .map(|k| {
            let start = length * k / count;
            let end = length * (k + 1) / count;
            (note.start_sample.saturating_add(start), (end - start).max(1))
        })
        .collect()
}

/// Packs the ENGINE-VISIBLE note list: authoring contracts minus
/// notes the comp filter mutes. Authoring metadata always keeps the
/// full list; every comparison against a live engine snapshot must
/// use this filtered pack (publish + history reconcile).
///
/// Batch 471: repeat_count expands here (see
/// `midi_note_playback_strikes`) so every comparison path sees the
/// same strikes. If expansion would exceed the packed-note cap,
/// the pack falls back to the unexpanded notes (declared: repeat
/// silently unavailable beyond the cap rather than truncating).
fn pack_midi_note_contracts_filtered(
    notes: &[MidiNoteContract],
    comp: Option<&crate::comping::CompingOrchestrator>,
) -> Vec<u64> {
    let mut order = (0..notes.len()).collect::<Vec<_>>();
    // Match the native store's stable start-sample ordering, including ties.
    order.sort_by_key(|&index| notes[index].start_sample);
    let audible: Vec<usize> = order
        .into_iter()
        .filter(|&index| {
            !notes[index].muted
                && comp.is_none_or(|comp| midi_note_audible_under_comp(&notes[index], comp))
        })
        .collect();
    let expanded_count: usize = audible
        .iter()
        .map(|&index| midi_note_playback_strikes(&notes[index]).len())
        .sum();
    let expand = expanded_count <= crate::midi_note_edit::MAX_PACKED_NOTES;
    let mut packed: Vec<u64> = Vec::new();
    for index in audible {
        let note = &notes[index];
        let strikes: Vec<(u64, u64)> = if expand {
            midi_note_playback_strikes(note)
        } else {
            vec![(note.start_sample, note.length_samples)]
        };
        for (start, length) in strikes {
            packed.extend([
                u64::from(note.track_id),
                u64::from(note.pitch),
                u64::from(note.velocity),
                u64::from(note.midi_channel),
                start,
                length,
                u64::from(note.probability),
                u64::from(note.region_id),
                u64::from(note.articulation),
                u64::from(note.volta),
            ]);
        }
    }
    packed
}

fn midi_contracts_from_packed(
    packed: &[u64],
    previous: &[MidiNoteContract],
) -> Option<Vec<MidiNoteContract>> {
    if packed.len() % 10 != 0 {
        return None;
    }
    let mut synced = Vec::with_capacity(packed.len() / 10);
    for chunk in packed.chunks_exact(10) {
        let previous = previous
            .iter()
            .find(|note| {
                note.track_id as u64 == chunk[0]
                    && note.region_id as u64 == chunk[7]
                    && note.pitch as u64 == chunk[1]
                    && note.velocity as u64 == chunk[2]
                    && note.midi_channel as u64 == chunk[3]
                    && note.start_sample == chunk[4]
                    && note.length_samples == chunk[5]
            })
            .or_else(|| {
                previous.iter().find(|note| {
                    note.track_id as u64 == chunk[0]
                        && note.region_id as u64 == chunk[7]
                        && note.pitch as u64 == chunk[1]
                        && note.midi_channel as u64 == chunk[3]
                        && note.start_sample == chunk[4]
                })
            });
        let note = MidiNoteContract {
            region_id: chunk[7] as u32,
            midi_channel: chunk[3] as u8,
            articulation: chunk[8] as u8,
            track_id: chunk[0] as u32,
            pitch: chunk[1] as u8,
            velocity: chunk[2] as u8,
            start_sample: chunk[4],
            length_samples: chunk[5],
            lyric: previous.map(|note| note.lyric.clone()).unwrap_or_default(),
            phoneme: previous
                .map(|note| note.phoneme.clone())
                .unwrap_or_default(),
            pitch_curve_cents: previous
                .map(|note| note.pitch_curve_cents.clone())
                .unwrap_or_default(),
            vibrato_depth_cents: previous
                .map(|note| note.vibrato_depth_cents)
                .unwrap_or_default(),
            vibrato_rate_millihz: previous
                .map(|note| note.vibrato_rate_millihz)
                .unwrap_or(5_000),
            portamento_samples: previous
                .map(|note| note.portamento_samples)
                .unwrap_or_default()
                .min(chunk[5].min(u64::from(u32::MAX)) as u32),
            probability: chunk[6] as u8,
            repeat_count: previous.map(|note| note.repeat_count).unwrap_or(1),
            take_id: 0,
            voice: 0,
            grace: false,
            stem_up: None,
            fermata: false,
            volta: chunk[9].min(2) as u8,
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
        
            muted: false,};
        if note.validate().is_err() {
            return None;
        }
        synced.push(note);
    }
    Some(synced)
}

fn midi_rates_for_notes(
    notes: &[MidiNoteContract],
) -> HashMap<(u32, u32, u8, u64), u16> {
    notes
        .iter()
        .map(|note| {
            (
                (note.track_id, note.region_id, note.pitch, note.start_sample),
                note.vibrato_rate_millihz,
            )
        })
        .collect()
}

/// Replace a generated realtime note while retaining the authoring fields that
/// are not represented in the packed native snapshot.
fn upsert_generated_midi_note(notes: &mut Vec<MidiNoteContract>, mut generated: MidiNoteContract) {
    let previous = notes
        .iter()
        .find(|note| {
            note.track_id == generated.track_id
                && note.pitch == generated.pitch
                && note.start_sample == generated.start_sample
        })
        .cloned();
    if let Some(previous) = previous {
        generated.lyric = previous.lyric;
        generated.phoneme = previous.phoneme;
        generated.pitch_curve_cents = previous.pitch_curve_cents;
        generated.vibrato_depth_cents = previous.vibrato_depth_cents;
        generated.vibrato_rate_millihz = previous.vibrato_rate_millihz;
        generated.portamento_samples = previous
            .portamento_samples
            .min(generated.length_samples.min(u64::from(u32::MAX)) as u32);
        generated.repeat_count = previous.repeat_count;
    }
    notes.retain(|note| {
        !(note.track_id == generated.track_id
            && note.pitch == generated.pitch
            && note.start_sample == generated.start_sample)
    });
    notes.push(generated);
}

fn valid_legacy_note_fields(
    pitch: u8,
    velocity: u8,
    start_sample: u64,
    length_samples: u64,
) -> bool {
    pitch <= 127
        && (1..=127).contains(&velocity)
        && length_samples != 0
        && start_sample.checked_add(length_samples).is_some()
}

fn midi_upsert_succeeded(result: Result<MidiNoteUpsertResult, ()>) -> bool {
    matches!(
        result,
        Ok(MidiNoteUpsertResult::Accepted | MidiNoteUpsertResult::Unchanged)
    )
}
