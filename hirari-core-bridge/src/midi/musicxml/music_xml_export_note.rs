

#[derive(Clone, Debug, PartialEq)]
pub struct MusicXmlExportNote {
    pub start_beat: f64,
    pub length_beats: f64,
    pub pitch: u8,
    pub velocity: u8,
    pub voice: u8,
    pub lyric: String,
    /// Emit `<grace/>` (batch 456).
    pub grace: bool,
    /// Emit a `<wedge>` direction (batch 500): 0 = none,
    /// 1/2 = crescendo start/stop, 3/4 = decrescendo start/stop.
    pub hairpin: u8,
    /// Emit `<notations>` marks (batch 501): fermata,
    /// breath-mark articulation, slur start/stop.
    pub fermata: bool,
    /// Emit `<ending>` directions (batch 568): 0 = none,
    /// 1 = first ending start, 2 = second ending start.
    pub volta: u8,
    pub breath: bool,
    pub slur_start: bool,
    pub slur_end: bool,
    /// Emit an `<octave-change>` direction (batch 503):
    /// 0 = none, 1/2 = up start/stop, 3/4 = down start/stop.
    pub ottava: u8,
    /// Emit an `<ornaments>` notation (batch 512): 0 none,
    /// 1 trill-mark, 2 turn, 3 inverted-turn, 4 mordent,
    /// 5 inverted-mordent, 6 shake, 7 schleifer.
    pub ornament: u8,
    /// Emit `<arpeggiate/>` (batch 514).
    pub arpeggio: bool,
    /// Emit `<tremolo>` (batch 516): slash count 0..=3.
    pub tremolo: u8,
    /// Emit `<glissando>` notations (batch 517): span start/end.
    pub gliss_start: bool,
    pub gliss_end: bool,
    /// Emit `<cue/>` (batch 518).
    pub cue: bool,
    /// Emit `<notehead>diamond</notehead>` (batch 519).
    pub harmonic: bool,
    /// Emit articulations `<fingering>` (batch 522): 0..=5.
    pub fingering: u8,
    /// Emit `<laissez-vibrer/>` (batch 526).
    pub let_ring: bool,
    /// Emit `<notehead>slash</notehead>` (batch 531).
    pub slash_head: bool,
    /// Emit technical `<string>` (batch 532): 0..=6.
    pub string_number: u8,
    /// Emit `<notehead parentheses="yes">` (with the head
    /// text above, or `normal` when no special head).
    pub parenthesized: bool,
    /// Emit `<stem>up|down</stem>` override: `Some(true)` =
    /// up, `Some(false)` = down, `None` = omit (auto).
    pub stem_up: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MusicXmlExportPart {
    pub name: String,
    pub notes: Vec<MusicXmlExportNote>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MusicXmlExportTempoEvent {
    pub beat: f64,
    pub bpm: f64,
}

/// Derives the MusicXML harmony kind (and `<degree>` list for
/// tones beyond the kind's base intervals) from chord
/// intervals (batch 505). Superset matching: extensions
/// beyond the kind's tones (e.g. a 9th over `dominant`) are
/// emitted as `add` `<degree>` elements so they survive the
/// round trip instead of being dropped.
fn musicxml_chord_kind(intervals: &[u8]) -> (&'static str, Vec<(u8, i32)>) {
    let has = |semitone: u8| intervals.contains(&semitone);
    let kind = if has(3) && has(6) && has(9) {
        "diminished-seventh"
    } else if has(3) && has(6) && has(10) {
        "half-diminished"
    } else if has(4) && has(8) && has(10) {
        "augmented-seventh"
    } else if has(3) && has(7) && has(11) {
        "minor-major"
    } else if has(4) && has(7) && has(11) {
        "major-seventh"
    } else if has(3) && has(7) && has(10) {
        "minor-seventh"
    } else if has(4) && has(7) && has(10) {
        "dominant"
    } else if !has(3) && !has(4) && has(5) {
        "suspended-fourth"
    } else if !has(3) && !has(4) && has(2) {
        "suspended-second"
    } else if has(4) && has(8) {
        "augmented"
    } else if has(3) && has(6) {
        "diminished"
    } else if has(4) {
        "major"
    } else if has(3) {
        "minor"
    } else if has(7) {
        "power"
    } else {
        "other"
    };
    let base = harmony_kind_intervals(kind);
    let mut unique: Vec<u8> = intervals.to_vec();
    unique.sort_unstable();
    unique.dedup();
    let degrees = unique
        .into_iter()
        .filter(|semitone| *semitone != 0 && !base.contains(semitone))
        .map(|semitone| {
            let wrap = u8::from(semitone / 12) * 7;
            let (degree, alter) = match semitone % 12 {
                1 => (2, -1),
                2 => (2, 0),
                3 => (3, -1),
                4 => (3, 0),
                5 => (4, 0),
                6 => (5, -1),
                7 => (5, 0),
                8 => (6, -1),
                9 => (6, 0),
                10 => (7, -1),
                11 => (7, 0),
                _ => (1, 0),
            };
            (degree + wrap, alter)
        })
        .collect();
    (kind, degrees)
}

/// One `<harmony>` element for a chord event (batch 505):
/// sharp-spelled root (matching export pitch spelling), kind
/// derived from intervals, `<offset>` in export divisions.
fn musicxml_harmony_xml(event: &MusicXmlChordEvent, offset: i64) -> String {
    let pc = event.root % 12;
    let step = ["C", "C", "D", "D", "E", "F", "F", "G", "G", "A", "A", "B"][pc as usize];
    let alter_xml = if matches!(pc, 1 | 3 | 6 | 8 | 10) {
        "<root-alter>1</root-alter>"
    } else {
        ""
    };
    let (kind, degrees) = musicxml_chord_kind(&event.intervals);
    let degree_xml = degrees
        .iter()
        .map(|(degree, alter)| {
            format!(
                "<degree><degree-value>{degree}</degree-value><degree-alter>{alter}</degree-alter><degree-type>add</degree-type></degree>"
            )
        })
        .collect::<String>();
    format!(
        "<harmony><root><root-step>{step}</root-step>{alter_xml}</root><kind>{kind}</kind>{degree_xml}<offset>{offset}</offset></harmony>"
    )
}

pub fn export_musicxml(
    parts: &[MusicXmlExportPart],
    time_signatures: &[MusicXmlTimeSignature],
    tempo_events: &[MusicXmlExportTempoEvent],
    title: &str,
    key_signature_events: &[crate::project_contracts::KeySignatureEventContract],
    fallback_key_signature: &KeySignatureContract,
    chord_events: &[MusicXmlChordEvent],
) -> Result<String, String> {
    export_musicxml_inner(
        parts,
        time_signatures,
        tempo_events,
        title,
        key_signature_events,
        fallback_key_signature,
        chord_events,
        &[],
    )
}

/// Like [`export_musicxml`] but also emits `<repeat>` barlines
/// for the given `(start_beat, end_beat)` range in every part
/// (batch 571): forward at the left barline of the bar
/// containing the start, backward at the right barline of the
/// bar containing the end. Ranges are snapped to containing
/// bars (declared; MusicXML repeats are barline-bound).
pub fn export_musicxml_with_repeat(
    parts: &[MusicXmlExportPart],
    time_signatures: &[MusicXmlTimeSignature],
    tempo_events: &[MusicXmlExportTempoEvent],
    title: &str,
    key_signature_events: &[crate::project_contracts::KeySignatureEventContract],
    fallback_key_signature: &KeySignatureContract,
    chord_events: &[MusicXmlChordEvent],
    repeat_ranges: &[(f64, f64)],
) -> Result<String, String> {
    export_musicxml_inner(
        parts,
        time_signatures,
        tempo_events,
        title,
        key_signature_events,
        fallback_key_signature,
        chord_events,
        repeat_ranges,
    )
}

#[allow(clippy::too_many_arguments)]
fn export_musicxml_inner(
    parts: &[MusicXmlExportPart],
    time_signatures: &[MusicXmlTimeSignature],
    tempo_events: &[MusicXmlExportTempoEvent],
    title: &str,
    key_signature_events: &[crate::project_contracts::KeySignatureEventContract],
    fallback_key_signature: &KeySignatureContract,
    chord_events: &[MusicXmlChordEvent],
    repeat_ranges: &[(f64, f64)],
) -> Result<String, String> {
    // Batch 590: canonicalize the written ranges (validate,
    // sort by start, dedupe near-identical pairs).
    let mut repeat_ranges: Vec<(f64, f64)> = repeat_ranges.to_vec();
    for &(repeat_start, repeat_end) in &repeat_ranges {
        if !repeat_start.is_finite()
            || !repeat_end.is_finite()
            || repeat_start < 0.0
            || repeat_end <= repeat_start
            || repeat_end > MAX_SCORE_BEATS
        {
            return Err("MusicXML repeat range is invalid".into());
        }
    }
    repeat_ranges.sort_by(|a, b| {
        a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1))
    });
    repeat_ranges.dedup_by(|a, b| {
        (a.0 - b.0).abs() <= 1.0e-6 && (a.1 - b.1).abs() <= 1.0e-6
    });
    if parts.is_empty() || parts.len() > MAX_PARTS || title.trim().is_empty() || title.len() > 256 {
        return Err("MusicXML export needs a title and 1–256 parts".into());
    }
    let signatures = if time_signatures.is_empty() {
        vec![MusicXmlTimeSignature {
            beat: 0.0,
            numerator: 4,
            denominator: 4,
        }]
    } else {
        time_signatures.to_vec()
    };
    let mut sorted_signatures = signatures;
    sorted_signatures.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    if sorted_signatures.iter().any(|event| {
        !event.beat.is_finite()
            || event.beat < 0.0
            || event.beat > MAX_SCORE_BEATS
            || event.numerator == 0
            || event.numerator > 32
            || !matches!(event.denominator, 1 | 2 | 4 | 8 | 16 | 32)
    }) {
        return Err("MusicXML time-signature map is invalid".into());
    }
    let mut sorted_tempos = tempo_events.to_vec();
    sorted_tempos.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    if sorted_tempos.len() > 100_000
        || sorted_tempos.iter().any(|event| {
            !event.beat.is_finite()
                || event.beat < 0.0
                || event.beat > MAX_SCORE_BEATS
                || !event.bpm.is_finite()
                || !(20.0..=300.0).contains(&event.bpm)
        })
    {
        return Err("MusicXML tempo map is invalid".into());
    }
    let mut sorted_chords = chord_events.to_vec();
    sorted_chords.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    if sorted_chords.len() > 100_000
        || sorted_chords.iter().any(|event| {
            !event.beat.is_finite()
                || event.beat < 0.0
                || event.beat > MAX_SCORE_BEATS
                || event.intervals.len() > 64
        })
    {
        return Err("MusicXML chord map is invalid".into());
    }
    let mut max_end = 0.0f64;
    for part in parts {
        for note in &part.notes {
            if !note.start_beat.is_finite()
                || !note.length_beats.is_finite()
                || note.start_beat < 0.0
                || note.length_beats <= 0.0
                || note.pitch > 127
                || note.start_beat + note.length_beats > MAX_SCORE_BEATS
                || note.velocity == 0
                || note.velocity > 127
                || note.voice > 15
            {
                return Err("MusicXML contains an invalid note".into());
            }
            max_end = max_end.max(note.start_beat + note.length_beats);
        }
    }
    let mut bars = Vec::new();
    let mut beat = 0.0f64;
    let mut signature_index = 0;
    let mut active_num = 4u8;
    let mut active_den = 4u8;
    while beat < max_end.max(1.0) || bars.is_empty() {
        while signature_index < sorted_signatures.len()
            && sorted_signatures[signature_index].beat <= beat + 0.000001
        {
            active_num = sorted_signatures[signature_index].numerator;
            active_den = sorted_signatures[signature_index].denominator;
            signature_index += 1;
        }
        let length = active_num as f64 * 4.0 / active_den as f64;
        if length <= 0.0 || bars.len() >= 100_000 {
            return Err("MusicXML score is too long".into());
        }
        bars.push((beat, length, active_num, active_den));
        beat += length;
    }
    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<score-partwise version=\"3.1\"><work><work-title>{}</work-title></work><part-list>",
        xml_escape(title)
    );
    for (index, part) in parts.iter().enumerate() {
        xml.push_str(&format!(
            "<score-part id=\"P{}\"><part-name>{}</part-name></score-part>",
            index + 1,
            xml_escape(&part.name)
        ));
    }
    xml.push_str("</part-list>");
    const DIVISIONS: u64 = 480;
    for (part_index, part) in parts.iter().enumerate() {
        if part.notes.len() > MAX_NOTES {
            return Err("MusicXML note count exceeds 1,000,000".into());
        }
        xml.push_str(&format!("<part id=\"P{}\">", part_index + 1));
        let mut emitted_dynamic: Option<u8> = None;
        let mut emitted_key: Option<KeySignatureContract> = None;
        let mut notes = part.notes.clone();
        notes.sort_by(|a, b| {
            a.start_beat
                .total_cmp(&b.start_beat)
                .then(a.pitch.cmp(&b.pitch))
        });
        // Batch 568: volta spans for this part (dedupe by
        // start beat; each span ends at the next volta start
        // or at the part end).
        let mut volta_starts: Vec<(f64, u8)> = notes
            .iter()
            .filter(|note| note.volta > 0)
            .map(|note| (note.start_beat, note.volta))
            .collect();
        volta_starts.sort_by(|a, b| a.0.total_cmp(&b.0));
        volta_starts.dedup_by(|a, b| (a.0 - b.0).abs() < 1.0e-6);
        let volta_spans: Vec<(f64, f64, u8)> = volta_starts
            .iter()
            .enumerate()
            .map(|(i, (start, ending))| {
                let end = volta_starts
                    .get(i + 1)
                    .map(|next| next.0)
                    .unwrap_or(f64::INFINITY);
                (*start, end, *ending)
            })
            .collect();
        let mut volta_started = vec![false; volta_spans.len()];
        let mut volta_stopped = vec![false; volta_spans.len()];
        for (bar_index, (bar_start, bar_length, numerator, denominator)) in bars.iter().enumerate()
        {
            xml.push_str(&format!("<measure number=\"{}\">", bar_index + 1));
            // Batches 465/478: key signature rides the first
            // measure and every bar where the timeline signature
            // changes (attributes open for time-signature events
            // too).
            let bar_key = crate::project_contracts::key_signature_at(
                key_signature_events,
                *bar_start,
                *fallback_key_signature,
            );
            let key_changed = emitted_key != Some(bar_key);
            if bar_index == 0
                || key_changed
                || sorted_signatures
                    .iter()
                    .any(|event| (event.beat - bar_start).abs() < 0.000001)
            {
                let key_xml = if bar_index == 0 || key_changed {
                    let mode = match bar_key.mode {
                        KeySignatureMode::Major => "major",
                        KeySignatureMode::Minor => "minor",
                    };
                    emitted_key = Some(bar_key);
                    format!(
                        "<key><fifths>{}</fifths><mode>{mode}</mode></key>",
                        bar_key.fifths
                    )
                } else {
                    String::new()
                };
                xml.push_str(&format!(
                    "<attributes><divisions>{DIVISIONS}</divisions>{key_xml}<time><beats>{numerator}</beats><beat-type>{denominator}</beat-type></time><clef><sign>G</sign><line>2</line></clef></attributes>"
                ));
            }
            let bar_end = bar_start + bar_length;
            // Batch 571/590: forward repeat at the left barline
            // of the bar containing a range start (every part).
            if repeat_ranges.iter().any(|(repeat_start, _)| {
                *repeat_start >= *bar_start - 0.000001 && *repeat_start < bar_end - 0.000001
            }) {
                xml.push_str(
                    "<barline location=\"left\"><repeat direction=\"forward\"/></barline>",
                );
            }
            if part_index == 0 {
                for event in sorted_tempos.iter().filter(|event| {
                    event.beat >= *bar_start - 0.000001 && event.beat < bar_end - 0.000001
                }) {
                    let offset =
                        ((event.beat - bar_start).max(0.0) * DIVISIONS as f64).round() as i64;
                    xml.push_str(&format!(
                        "<direction><direction-type><words>Tempo</words></direction-type><offset>{offset}</offset><sound tempo=\"{:.3}\"/></direction>",
                        event.bpm
                    ));
                }
                // Batch 505: chord symbols ride part 0's bars
                // with the same offset placement as tempo marks.
                for event in sorted_chords.iter().filter(|event| {
                    event.beat >= *bar_start - 0.000001 && event.beat < bar_end - 0.000001
                }) {
                    let offset =
                        ((event.beat - bar_start).max(0.0) * DIVISIONS as f64).round() as i64;
                    xml.push_str(&musicxml_harmony_xml(event, offset));
                }
            }
            let mut segments = Vec::new();
            for note in &notes {
                let note_end = note.start_beat + note.length_beats;
                if note.start_beat >= bar_end || note_end <= *bar_start {
                    continue;
                }
                // Batch 470: a grace note never splits across
                // barlines (it steals time, so it owns no span in
                // the file); it emits once, in the bar its end
                // falls in, untied, with duration 0 below.
                if note.grace {
                    if note_end <= bar_end + 0.000001 {
                        segments.push((note, note.start_beat, note.length_beats, false, false));
                    }
                    continue;
                }
                let start = note.start_beat.max(*bar_start);
                let end = note_end.min(bar_end);
                segments.push((
                    note,
                    start,
                    end - start,
                    note.start_beat < start,
                    note_end > end,
                ));
            }
            segments.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.pitch.cmp(&b.0.pitch)));
            let mut cursor = 0u64;
            // Batch 486: consecutive grace segments sharing an
            // onset are a grace chord — later mates carry <chord/>
            // so steal-import regroups them onto one onset.
            let mut prev_grace_start: Option<f64> = None;
            for (note, start, duration_beats, tie_stop, tie_start) in segments {
                let start_tick = ((start - bar_start) * DIVISIONS as f64).round() as u64;
                // Batch 470: grace notes write duration 0 (they
                // steal time on import; their written value rides
                // in <type>), so the following note's file onset
                // coincides with the grace's end.
                let duration = if note.grace {
                    0
                } else {
                    (duration_beats * DIVISIONS as f64).round().max(1.0) as u64
                };
                // Grace segments emit no backup/forward and never
                // move the file cursor (batch 470): positioned by
                // file order alone, a steal-importer places them
                // ending at the following note's onset. The
                // following note then needs no forward either when
                // its onset is the cursor (the common case).
                if !note.grace && start_tick < cursor {
                    xml.push_str(&format!(
                        "<backup><duration>{}</duration></backup>",
                        cursor - start_tick
                    ));
                } else if !note.grace && start_tick > cursor {
                    xml.push_str(&format!(
                        "<forward><duration>{}</duration></forward>",
                        start_tick - cursor
                    ));
                }
                let pitch_class = note.pitch % 12;
                let step = ["C", "C", "D", "D", "E", "F", "F", "G", "G", "A", "A", "B"]
                    [pitch_class as usize];
                let alter = match pitch_class {
                    1 | 3 | 6 | 8 | 10 => "<alter>1</alter>",
                    _ => "",
                };
                let octave = i16::from(note.pitch / 12) - 1;
                let tie_stop_xml = if tie_stop { "<tie type=\"stop\"/>" } else { "" };
                let (note_type, dot_count) = musicxml_type(duration_beats);
                let dots = "<dot/>".repeat(dot_count);
                // Batch 501: one <notations> element carries ties
                // plus the authored fermata / slur / breath marks.
                // Fermata carries no type attribute (placement is
                // derived from stem direction on read, declared);
                // a note closing one slur and opening the next
                // emits stop before start.
                let notations = {
                    let mut inner = String::new();
                    if tie_stop {
                        inner.push_str("<tied type=\"stop\"/>");
                    }
                    if tie_start {
                        inner.push_str("<tied type=\"start\"/>");
                    }
                    if note.slur_end {
                        inner.push_str("<slur type=\"stop\"/>");
                    }
                    if note.slur_start {
                        inner.push_str("<slur type=\"start\"/>");
                    }
                    if note.gliss_end {
                        inner.push_str("<glissando type=\"stop\"/>");
                    }
                    if note.gliss_start {
                        inner.push_str("<glissando type=\"start\"/>");
                    }
                    if note.fermata {
                        inner.push_str("<fermata/>");
                    }
                    if note.let_ring {
                        inner.push_str("<laissez-vibrer/>");
                    }
                    // Batch 522: breath-mark and fingering share
                    // one articulations element (codes above the
                    // supported ranges emit nothing — declared).
                    let mut articulations = String::new();
                    if note.breath {
                        articulations.push_str("<breath-mark/>");
                    }
                    if (1..=5).contains(&note.fingering) {
                        articulations.push_str(&format!("<fingering>{}</fingering>", note.fingering));
                    }
                    if !articulations.is_empty() {
                        inner.push_str(&format!("<articulations>{articulations}</articulations>"));
                    }
                    if (1..=6).contains(&note.string_number) {
                        inner.push_str(&format!(
                            "<technical><string>{}</string></technical>",
                            note.string_number
                        ));
                    }
                    if note.arpeggio {
                        inner.push_str("<arpeggiate/>");
                    }
                    // Batch 516: tremolo slash count (codes
                    // above 3 emit nothing — declared).
                    if (1..=3).contains(&note.tremolo) {
                        inner.push_str(&format!(
                            "<tremolo type=\"single\">{}</tremolo>",
                            note.tremolo
                        ));
                    }
                    // Batch 512: ornament marks (unknown codes
                    // above 7 emit nothing — declared).
                    let ornament_xml = match note.ornament {
                        1 => "<ornaments><trill-mark/></ornaments>",
                        2 => "<ornaments><turn/></ornaments>",
                        3 => "<ornaments><inverted-turn/></ornaments>",
                        4 => "<ornaments><mordent/></ornaments>",
                        5 => "<ornaments><inverted-mordent/></ornaments>",
                        6 => "<ornaments><shake/></ornaments>",
                        7 => "<ornaments><schleifer/></ornaments>",
                        _ => "",
                    };
                    inner.push_str(ornament_xml);
                    if inner.is_empty() {
                        String::new()
                    } else {
                        format!("<notations>{inner}</notations>")
                    }
                };
                let lyric = if !tie_stop && !note.lyric.is_empty() {
                    format!("<lyric><text>{}</text></lyric>", xml_escape(&note.lyric))
                } else {
                    String::new()
                };
                let voice = (note.voice + 1).max(1);
                // Emit a dynamic marking when the note's velocity
                // exactly matches a standard level and differs from
                // the prevailing emitted marking, so notation apps
                // without velocity playback still read the shaping.
                let dynamic_xml = match (!tie_stop, velocity_dynamic(note.velocity)) {
                    (true, Some(marking)) if emitted_dynamic != Some(note.velocity) => {
                        emitted_dynamic = Some(note.velocity);
                        format!(
                            "<direction><direction-type><dynamics><{marking}/></dynamics></direction-type></direction>"
                        )
                    }
                    _ => String::new(),
                };
                // Batch 500: hairpin wedge direction for the
                // note's span role (skipped on tie continuations
                // like dynamics — they merge on re-import).
                let wedge_xml = if tie_stop {
                    String::new()
                } else {
                    match note.hairpin {
                        1 => "<direction><direction-type><wedge type=\"crescendo\"/></direction-type></direction>".to_owned(),
                        2 => "<direction><direction-type><wedge type=\"stop\"/></direction-type></direction>".to_owned(),
                        3 => "<direction><direction-type><wedge type=\"decrescendo\"/></direction-type></direction>".to_owned(),
                        4 => "<direction><direction-type><wedge type=\"stop\"/></direction-type></direction>".to_owned(),
                        _ => String::new(),
                    }
                };
                // Batch 503: ottava octave-change direction for
                // the note's span role (skipped on tie
                // continuations like wedges).
                let octave_xml = if tie_stop {
                    String::new()
                } else {
                    match note.ottava {
                        1 => "<direction><direction-type><octave-change type=\"up\"/></direction-type></direction>".to_owned(),
                        2 => "<direction><direction-type><octave-change type=\"stop\"/></direction-type></direction>".to_owned(),
                        3 => "<direction><direction-type><octave-change type=\"down\"/></direction-type></direction>".to_owned(),
                        4 => "<direction><direction-type><octave-change type=\"stop\"/></direction-type></direction>".to_owned(),
                        // Batch 600: two-octave forms.
                        5 => "<direction><direction-type><octave-change type=\"15ma\"/></direction-type></direction>".to_owned(),
                        6 => "<direction><direction-type><octave-change type=\"stop\"/></direction-type></direction>".to_owned(),
                        7 => "<direction><direction-type><octave-change type=\"15mb\"/></direction-type></direction>".to_owned(),
                        8 => "<direction><direction-type><octave-change type=\"stop\"/></direction-type></direction>".to_owned(),
                        _ => String::new(),
                    }
                };
                // Batch 568: volta ending directions — start
                // once per span at its first note, stop before
                // the first segment at/after the span end.
                let mut volta_xml = String::new();
                if !note.grace && !tie_stop {
                    for (idx, (span_start, span_end, ending)) in volta_spans.iter().enumerate() {
                        if (note.start_beat - span_start).abs() < 1.0e-6 && !volta_started[idx] {
                            volta_started[idx] = true;
                            volta_xml.push_str(&format!(
                                "<direction placement=\"above\"><direction-type><ending number=\"{ending}\" type=\"start\"/></direction-type></direction>"
                            ));
                        }
                        if !volta_stopped[idx] && start >= *span_end - 1.0e-6 {
                            volta_stopped[idx] = true;
                            volta_xml.push_str(
                                "<direction><direction-type><ending type=\"stop\"/></direction-type></direction>",
                            );
                        }
                    }
                }
                let grace_xml = if note.grace { "<grace/>" } else { "" };
                let cue_xml = if note.cue { "<cue/>" } else { "" };
                let notehead_xml = match (note.harmonic, note.slash_head, note.parenthesized) {
                    (true, _, true) => "<notehead parentheses=\"yes\">diamond</notehead>",
                    (true, _, false) => "<notehead>diamond</notehead>",
                    (false, true, true) => "<notehead parentheses=\"yes\">slash</notehead>",
                    (false, true, false) => "<notehead>slash</notehead>",
                    (false, false, true) => "<notehead parentheses=\"yes\">normal</notehead>",
                    (false, false, false) => "",
                };
                let stem_xml = match note.stem_up {
                    Some(true) => "<stem>up</stem>",
                    Some(false) => "<stem>down</stem>",
                    None => "",
                };
                let chord_xml = if note.grace && prev_grace_start == Some(start) {
                    "<chord/>"
                } else {
                    ""
                };
                if note.grace {
                    prev_grace_start = Some(start);
                }
                xml.push_str(&format!(
                    "{volta_xml}{dynamic_xml}{wedge_xml}{octave_xml}<note>{grace_xml}{cue_xml}{chord_xml}<pitch><step>{step}</step>{alter}<octave>{octave}</octave></pitch><duration>{duration}</duration>{tie_stop_xml}<voice>{voice}</voice><type>{note_type}</type>{dots}{notehead_xml}{stem_xml}<play><other-play type=\"velocity\">{}</other-play></play>{notations}{lyric}</note>",
                    note.velocity,
                ));
                if !note.grace {
                    cursor = start_tick.saturating_add(duration);
                }
            }
            // Batch 568: close any volta span ending in this
            // bar (or still open at the part end) before the
            // measure closes.
            {
                let closing: Vec<usize> = volta_spans
                    .iter()
                    .enumerate()
                    .filter(|(idx, (_, span_end, _))| {
                        !volta_stopped[*idx]
                            && (*span_end <= bar_end + 1.0e-6 || bar_index + 1 == bars.len())
                    })
                    .map(|(idx, _)| idx)
                    .collect();
                for idx in closing {
                    volta_stopped[idx] = true;
                    xml.push_str(
                        "<direction><direction-type><ending type=\"stop\"/></direction-type></direction>",
                    );
                }
            }
            // Batch 571: backward repeat at the right barline
            // of the bar containing the range end (in every
            // part; ranges ending past the final bar emit no
            // backward — declared clip by the score end).
            if repeat_ranges.iter().any(|(_, repeat_end)| {
                *repeat_end > *bar_start + 0.000001 && *repeat_end <= bar_end + 0.000001
            }) {
                xml.push_str(
                    "<barline location=\"right\"><repeat direction=\"backward\"/></barline>",
                );
            }
            xml.push_str("</measure>");
        }
        xml.push_str("</part>");
    }
    xml.push_str("</score-partwise>\n");
    if xml.len() > MAX_XML_BYTES {
        return Err("MusicXML export exceeds the 64 MiB limit".into());
    }
    Ok(xml)
}
