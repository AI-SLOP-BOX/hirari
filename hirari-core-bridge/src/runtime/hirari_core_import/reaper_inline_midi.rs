// Inline REAPER `.RPP` MIDI source parsing (`HASDATA` / `E` events).

#[derive(Clone, Copy)]
struct ReaperInlineMidiEvent {
    offset: f64,
    status: u8,
    data1: u8,
    data2: u8,
}

struct ReaperInlineMidi {
    ppq: f64,
    events: Vec<ReaperInlineMidiEvent>,
}

impl Default for ReaperInlineMidi {
    fn default() -> Self {
        Self {
            ppq: 960.0,
            events: Vec::new(),
        }
    }
}

struct ReaperInlineMidiNote {
    pitch: u8,
    channel: u8,
    velocity: u8,
    start_beat: f64,
    length_beats: f64,
}

fn rpp_parse_hex_u8(token: &str) -> Option<u8> {
    let trimmed = token.trim().trim_start_matches("0x").trim_start_matches("0X");
    u8::from_str_radix(trimmed, 16).ok()
}

fn rpp_inline_midi_hasdata(inline: &mut ReaperInlineMidi, tokens: &[String]) {
    if let Some(ppq) = tokens.get(2).and_then(|value| value.parse::<f64>().ok()) {
        if ppq.is_finite() && (1.0..=100_000.0).contains(&ppq) {
            inline.ppq = ppq;
        }
    }
}

fn rpp_inline_midi_event(inline: &mut ReaperInlineMidi, tokens: &[String]) {
    if inline.events.len() >= 65_536 {
        return;
    }
    let offset = tokens.get(1).and_then(|value| value.parse::<f64>().ok());
    let status = tokens.get(2).and_then(|token| rpp_parse_hex_u8(token));
    let data1 = tokens.get(3).and_then(|token| rpp_parse_hex_u8(token));
    let data2 = tokens
        .get(4)
        .and_then(|token| rpp_parse_hex_u8(token))
        .unwrap_or(0);
    if let (Some(offset), Some(status), Some(data1)) = (offset, status, data1) {
        if offset.is_finite() && offset >= 0.0 {
            inline.events.push(ReaperInlineMidiEvent {
                offset,
                status,
                data1,
                data2,
            });
        }
    }
}

fn rpp_inline_midi_notes(
    inline: &ReaperInlineMidi,
    item_length_beats: Option<f64>,
) -> Vec<ReaperInlineMidiNote> {
    let ppq = inline.ppq.max(1.0);
    let mut events: Vec<(f64, usize, ReaperInlineMidiEvent)> = inline
        .events
        .iter()
        .enumerate()
        .map(|(index, event)| (event.offset, index, *event))
        .collect();
    events.sort_by(|left, right| {
        left.0
            .total_cmp(&right.0)
            .then_with(|| left.1.cmp(&right.1))
    });
    let mut active: std::collections::BTreeMap<(u8, u8), (f64, u8)> =
        std::collections::BTreeMap::new();
    let mut notes = Vec::new();
    let mut last_beat = 0.0f64;
    for (offset, _, event) in events {
        let beat = offset / ppq;
        last_beat = last_beat.max(beat);
        let channel = event.status & 0x0F;
        let kind = event.status & 0xF0;
        let key = (channel, event.data1.min(127));
        if kind == 0x90 && event.data2 > 0 {
            if let Some((start, velocity)) = active.remove(&key) {
                let length = (beat - start).max(1.0 / ppq);
                notes.push(ReaperInlineMidiNote {
                    pitch: key.1,
                    channel,
                    velocity,
                    start_beat: start,
                    length_beats: length,
                });
            }
            if notes.len() < 100_000 {
                active.insert(key, (beat, event.data2.clamp(1, 127)));
            }
        } else if kind == 0x80 || (kind == 0x90 && event.data2 == 0) {
            if let Some((start, velocity)) = active.remove(&key) {
                let length = (beat - start).max(1.0 / ppq);
                notes.push(ReaperInlineMidiNote {
                    pitch: key.1,
                    channel,
                    velocity,
                    start_beat: start,
                    length_beats: length,
                });
            }
        }
    }
    let fallback_end = item_length_beats
        .filter(|length| length.is_finite() && *length > 0.0)
        .unwrap_or(last_beat + 1.0);
    for ((channel, pitch), (start, velocity)) in active {
        let end = fallback_end.max(start + 1.0 / ppq);
        notes.push(ReaperInlineMidiNote {
            pitch,
            channel,
            velocity,
            start_beat: start,
            length_beats: (end - start).max(1.0 / ppq),
        });
    }
    notes
}

fn rpp_note_contract(
    track_id: u32,
    pitch: u8,
    channel: u8,
    velocity: u8,
    start_sample: u64,
    length_samples: u64,
) -> crate::project_contracts::MidiNoteContract {
    crate::project_contracts::MidiNoteContract {
        track_id,
        region_id: 0,
        pitch: pitch.min(127),
        midi_channel: channel.min(15),
        articulation: 0,
        velocity: velocity.clamp(1, 127),
        start_sample,
        length_samples: length_samples.max(1),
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
        muted: false,
    }
}

fn rpp_inline_midi_contracts(
    core: &HirariCore,
    track_id: u32,
    inline: &ReaperInlineMidi,
    item_start_beat: f64,
    item_length_beats: Option<f64>,
) -> Vec<crate::project_contracts::MidiNoteContract> {
    let mut contracts = Vec::new();
    for note in rpp_inline_midi_notes(inline, item_length_beats) {
        if contracts.len() >= 100_000 {
            break;
        }
        let start_beat = item_start_beat + note.start_beat;
        let start_sample = core.beats_to_samples(start_beat);
        let end_sample = core.beats_to_samples(start_beat + note.length_beats);
        let contract = rpp_note_contract(
            track_id,
            note.pitch,
            note.channel,
            note.velocity,
            start_sample,
            end_sample.saturating_sub(start_sample),
        );
        if contract.validate().is_ok() {
            contracts.push(contract);
        }
    }
    contracts
}
