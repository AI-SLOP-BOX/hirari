

pub fn parse_musicxml(xml: &str) -> Result<MusicXmlScore, String> {
    if xml.is_empty() || xml.len() > MAX_XML_BYTES {
        return Err("MusicXML must be between 1 byte and 64 MiB".into());
    }
    let document = Document::parse(xml).map_err(|error| format!("invalid MusicXML: {error}"))?;
    let root = document.root_element();
    if root.tag_name().name() != "score-partwise" {
        return Err("only MusicXML score-partwise files are supported".into());
    }
    if document.descendants().take(MAX_NOTES * 8 + 1).count() > MAX_NOTES * 8 {
        return Err("MusicXML contains too many XML elements".into());
    }
    let title = child(root, "work")
        .and_then(|work| child_text(work, "work-title"))
        .unwrap_or("Imported Score")
        .chars()
        .filter(|character| !character.is_control())
        .take(256)
        .collect::<String>();
    let mut names = HashMap::new();
    if let Some(part_list) = child(root, "part-list") {
        for metadata in part_list
            .children()
            .filter(|node| node.is_element() && node.tag_name().name() == "score-part")
        {
            let id = metadata.attribute("id").unwrap_or_default();
            let name = child_text(metadata, "part-name").unwrap_or("Part");
            names.insert(id.to_owned(), name.chars().take(64).collect::<String>());
        }
    }
    let xml_parts = root
        .children()
        .filter(|node| node.is_element() && node.tag_name().name() == "part")
        .collect::<Vec<_>>();
    if xml_parts.is_empty() || xml_parts.len() > MAX_PARTS {
        return Err("MusicXML must contain 1–256 parts".into());
    }

    let mut parts = Vec::with_capacity(xml_parts.len());
    let mut score_time_signatures = Vec::new();
    let mut score_tempo_events = Vec::new();
    let mut score_chord_events: Vec<MusicXmlChordEvent> = Vec::new();
    let mut score_key_signature_events: Vec<
        crate::project_contracts::KeySignatureEventContract,
    > = Vec::new();
    // Batch 571: first complete repeat pair from part 0.
    // Batch 589: every complete pair is collected.
    let mut score_repeat_range: Option<(f64, f64)> = None;
    let mut score_repeat_ranges: Vec<(f64, f64)> = Vec::new();
    for (part_index, part) in xml_parts.into_iter().enumerate() {
        let part_name = names
            .get(part.attribute("id").unwrap_or_default())
            .cloned()
            .unwrap_or_else(|| format!("Part {}", part_index + 1));
        let mut divisions = 1u32;
        let mut numerator = 4u8;
        let mut denominator = 4u8;
        let mut measure_start = 0.0f64;
        let mut notes = Vec::<MusicXmlNote>::new();
        let mut tied_notes = HashMap::<(u8, u8), usize>::new();
        // Prevailing dynamic marking (persists across measures until
        // the next <dynamics> direction in this part).
        let mut current_dynamic: Option<u8> = None;
        // Batch 500 wedge state (per part, persists across
        // measures): `hairpin_open` is the start code (1/3) of
        // the currently open span; `pending_hairpin_start` /
        // `pending_hairpin_stop` are consumed by the next pushed
        // note (file-order semantics like dynamics; a stop and a
        // start landing on the same note resolve to the stop —
        // declared, one role per note).
        let mut hairpin_open: Option<u8> = None;
        let mut pending_hairpin_start: Option<u8> = None;
        let mut pending_hairpin_stop: Option<u8> = None;
        // Batch 503 octave-change state (same machine as the
        // wedge state above: open start code 1/3, pending
        // start/stop consumed by the next pushed note, stop
        // wins a shared boundary).
        let mut ottava_open: Option<u8> = None;
        let mut pending_ottava_start: Option<u8> = None;
        let mut pending_ottava_stop: Option<u8> = None;
        // Batch 568 volta state (per part, persists across
        // measures): the currently open ending number, applied
        // to every note until a stop ending clears it.
        let mut volta_open: u8 = 0;
        // Batch 599: prevailing transposition (per part): the
        // chromatic shift written pitch -> sounding pitch.
        // Diatonic-only transpositions keep their written
        // spelling pitch class (chromatic is what MIDI needs;
        // spelling is re-derived from sounding pitch + key).
        let mut transpose_chromatic: i32 = 0;
        // Batch 571: pending forward-repeat beat for this part.
        let mut pending_repeat_forward: Option<f64> = None;
        let mut part_time_signatures = Vec::new();
        let mut part_tempo_events = Vec::new();
        for measure in part
            .children()
            .filter(|node| node.is_element() && node.tag_name().name() == "measure")
        {
            if let Some(attributes) = measure
                .children()
                .find(|node| node.is_element() && node.tag_name().name() == "attributes")
            {
                if let Some(value) =
                    child_text(attributes, "divisions").and_then(|value| value.parse::<u32>().ok())
                {
                    if value == 0 || value > 1_000_000 {
                        return Err("MusicXML divisions are out of range".into());
                    }
                    divisions = value;
                }
                // Batch 599: <transpose> (every part): prevailing
                // chromatic shift for following pitched notes.
                // Unparseable values leave the shift unchanged.
                if let Some(transpose) = child(attributes, "transpose") {
                    if let Some(value) = child_text(transpose, "chromatic")
                        .and_then(|value| value.trim().parse::<i32>().ok())
                    {
                        transpose_chromatic = value.clamp(-24, 24);
                    }
                }
                // Batches 465/478: part 0's <key> stream becomes
                // the timeline — one event per actual change at
                // its measure start (same-beat repeats replace).
                // Invalid fifths read as absent.
                if part_index == 0 {
                    if let Some(key) = child(attributes, "key") {
                        let fifths = child_text(key, "fifths")
                            .and_then(|value| value.trim().parse::<i32>().ok())
                            .and_then(|value| i8::try_from(value).ok());
                        if let Some(fifths) = fifths {
                            let minor = child_text(key, "mode")
                                .is_some_and(|value| value.trim() == "minor");
                            let current = score_key_signature_events
                                .last()
                                .map(|event| (event.fifths, event.minor));
                            if current != Some((fifths, minor)) {
                                let event =
                                    crate::project_contracts::KeySignatureEventContract {
                                        beat: measure_start,
                                        fifths,
                                        minor,
                                    };
                                match score_key_signature_events.last_mut() {
                                    Some(last)
                                        if last.beat.total_cmp(&measure_start)
                                            == std::cmp::Ordering::Equal =>
                                    {
                                        *last = event;
                                    }
                                    _ => score_key_signature_events.push(event),
                                }
                            }
                        }
                    }
                }
                if let Some((beats, beat_type)) = parse_meter(attributes) {
                    numerator = beats;
                    denominator = beat_type;
                    if part_time_signatures
                        .last()
                        .is_none_or(|event: &MusicXmlTimeSignature| {
                            event.numerator != numerator || event.denominator != denominator
                        })
                    {
                        part_time_signatures.push(MusicXmlTimeSignature {
                            beat: measure_start,
                            numerator,
                            denominator,
                        });
                    }
                }
            }
            let mut cursor = 0.0f64;
            let mut last_note_start = 0.0f64;
            let mut measure_extent = 0.0f64;
            // Batch 571: a backward repeat in this measure,
            // resolved once the measure length is known below.
            let mut pending_repeat_backward = false;
            // Batch 470 grace steal: grace notes are pushed with a
            // placeholder onset and collected here as onset GROUPS
            // (batch 486: a <chord/> grace joins the previous
            // group and shares its onset); the next main onset
            // (or backup/forward, or measure end) flushes the
            // groups ending exactly at that cursor, in file order,
            // each group occupying its longest member's span.
            let mut pending_grace_groups: Vec<Vec<usize>> = Vec::new();
            macro_rules! flush_pending_graces {
                () => {
                    if !pending_grace_groups.is_empty() {
                        let lens: Vec<f64> = pending_grace_groups
                            .iter()
                            .map(|group| {
                                group
                                    .iter()
                                    .map(|&index| notes[index].length_beats)
                                    .fold(0.0f64, f64::max)
                            })
                            .collect();
                        let total: f64 = lens.iter().sum();
                        let mut pos = (cursor - total).max(0.0);
                        for (group, len) in pending_grace_groups.iter().zip(&lens) {
                            for &index in group {
                                notes[index].start_beat = measure_start + pos;
                            }
                            pos += len;
                        }
                        pending_grace_groups.clear();
                    }
                };
            }
            for element in measure.children().filter(Node::is_element) {
                match element.tag_name().name() {
                    "direction" => {
                        if let Some(velocity) = direction_dynamic_velocity(element) {
                            current_dynamic = Some(velocity);
                        }
                        match direction_wedge_type(element) {
                            Some("crescendo") => {
                                hairpin_open = Some(1);
                                pending_hairpin_start = Some(1);
                            }
                            Some("decrescendo") => {
                                hairpin_open = Some(3);
                                pending_hairpin_start = Some(3);
                            }
                            Some("stop") => {
                                // An unmatched stop (nothing open)
                                // is ignored (declared).
                                pending_hairpin_stop =
                                    hairpin_open.map(|start| if start == 1 { 2 } else { 4 });
                                hairpin_open = None;
                            }
                            _ => {}
                        }
                        // Batch 568: ending directions open/
                        // close the volta state for following notes.
                        match direction_ending(element) {
                            Some((number, "start")) if number > 0 => {
                                volta_open = number;
                            }
                            Some((_, "stop")) => {
                                volta_open = 0;
                            }
                            _ => {}
                        }
                        match direction_octave_change_type(element) {
                            // Batch 600: eighth forms alias the
                            // 8va/8vb codes; 15ma/15mb are the
                            // two-octave codes 5/7 (ends are +1).
                            Some("up") | Some("eighth-up") => {
                                ottava_open = Some(1);
                                pending_ottava_start = Some(1);
                            }
                            Some("15ma") => {
                                ottava_open = Some(5);
                                pending_ottava_start = Some(5);
                            }
                            Some("down") | Some("eighth-down") => {
                                ottava_open = Some(3);
                                pending_ottava_start = Some(3);
                            }
                            Some("15mb") => {
                                ottava_open = Some(7);
                                pending_ottava_start = Some(7);
                            }
                            Some("stop") => {
                                pending_ottava_stop = ottava_open.map(|start| start + 1);
                                ottava_open = None;
                            }
                            _ => {}
                        }
                        if let Some(sound) = child(element, "sound") {
                            if let Some(bpm) = sound
                                .attribute("tempo")
                                .and_then(|value| value.parse::<f64>().ok())
                                .filter(|value| value.is_finite() && (20.0..=300.0).contains(value))
                            {
                                let offset = child_text(element, "offset")
                                    .and_then(|value| value.parse::<i64>().ok())
                                    .unwrap_or(0);
                                let event_beat =
                                    measure_start + cursor + offset as f64 / divisions as f64;
                                if event_beat >= 0.0 && event_beat <= MAX_SCORE_BEATS {
                                    part_tempo_events.push(MusicXmlTempoEvent {
                                        beat: event_beat,
                                        bpm,
                                    });
                                }
                            }
                        }
                    }
                    // Batch 568: <barline><ending type="stop"/>
                    // closes the open volta after the bar's notes.
                    "barline" => {
                        if let Some(ending) = child(element, "ending") {
                            if ending.attribute("type") == Some("stop") {
                                volta_open = 0;
                            }
                        }
                        // Batch 571: repeat barlines (part 0
                        // only, first complete pair wins).
                        if part_index == 0 {
                            if let Some(repeat) = child(element, "repeat") {
                                match repeat.attribute("direction") {
                                    Some("forward") => {
                                        if pending_repeat_forward.is_none() {
                                            pending_repeat_forward = Some(measure_start);
                                        }
                                    }
                                    Some("backward") => {
                                        pending_repeat_backward = true;
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                    // Batch 505: <harmony> chord symbols at the
                    // current cursor (plus <offset>), collected
                    // across parts in file order.
                    "harmony" => {
                        let offset = child_text(element, "offset")
                            .and_then(|value| value.trim().parse::<i64>().ok())
                            .unwrap_or(0);
                        let beat =
                            measure_start + cursor + offset as f64 / divisions as f64;
                        if let Some(event) = harmony_chord_event(element, beat) {
                            score_chord_events.push(event);
                        }
                    }
                    "backup" | "forward" => {
                        flush_pending_graces!();
                        let duration = child_text(element, "duration")
                            .and_then(|value| value.parse::<u64>().ok())
                            .ok_or_else(|| {
                                "MusicXML backup/forward has invalid duration".to_owned()
                            })?;
                        let delta = duration as f64 / divisions as f64;
                        if element.tag_name().name() == "backup" {
                            cursor = (cursor - delta).max(0.0);
                        } else {
                            cursor += delta;
                        }
                    }
                    "note" => {
                        let duration = child_text(element, "duration")
                            .and_then(|value| value.parse::<u64>().ok())
                            .unwrap_or(0);
                        let grace = child(element, "grace").is_some();
                        let cue = child(element, "cue").is_some();
                        let harmonic = child_text(element, "notehead")
                            .is_some_and(|value| value.trim() == "diamond");
                        let slash_head = child_text(element, "notehead")
                            .is_some_and(|value| value.trim() == "slash");
                        let parenthesized = child(element, "notehead")
                            .and_then(|notehead| notehead.attribute("parentheses"))
                            .is_some_and(|value| value.trim() == "yes");
                        // <stem>up</stem> / down map to the
                        // override; `none`, an absent element,
                        // and any other value read as auto
                        // (None — declared).
                        let stem_up = match child_text(element, "stem") {
                            Some("up") => Some(true),
                            Some("down") => Some(false),
                            _ => None,
                        };
                        if duration == 0 && !grace {
                            continue;
                        }
                        let chord = child(element, "chord").is_some();
                        // Batch 470 steal: a sounding onset flushes
                        // pending graces ending exactly here; the
                        // onset itself sits at the un-advanced
                        // cursor (graces never moved it).
                        let had_pending_graces = !pending_grace_groups.is_empty();
                        if !grace {
                            flush_pending_graces!();
                        }
                        let note_start = if chord {
                            if had_pending_graces {
                                cursor
                            } else {
                                last_note_start
                            }
                        } else {
                            cursor
                        };
                        let length = if grace && duration == 0 {
                            grace_type_length_beats(element)
                        } else {
                            duration as f64 / divisions as f64
                        };
                        let note_end = note_start + length;
                        if duration > 1_000_000_000
                            || note_end > MAX_SCORE_BEATS
                            || measure_start + note_end > MAX_SCORE_BEATS
                        {
                            return Err(
                                "MusicXML note position or duration exceeds the project limit"
                                    .into(),
                            );
                        }
                        if !grace {
                            measure_extent = measure_extent.max(note_end);
                        }
                        if !chord && !grace {
                            last_note_start = note_start;
                        }
                        if child(element, "rest").is_none() {
                            let pitched =
                                child(element, "pitch").and_then(pitch_from_node);
                            let pitch =
                                pitched.or_else(|| {
                                    child(element, "unpitched")
                                        .and_then(unpitched_display_pitch)
                                });
                            let Some(pitch) = pitch else {
                                if !chord && !grace {
                                    cursor += length;
                                }
                                continue;
                            };
                            // Batch 599: written -> sounding pitch
                            // for pitched notes (unpitched display
                            // pitches are staff positions, not
                            // transposed — declared).
                            let pitch = if pitched.is_some() {
                                (i32::from(pitch) + transpose_chromatic).clamp(0, 127) as u8
                            } else {
                                pitch
                            };
                            let voice_number = child_text(element, "voice")
                                .and_then(|value| value.parse::<u16>().ok())
                                .unwrap_or(1)
                                .clamp(1, 16);
                            let voice = (voice_number - 1) as u8;
                            let start_beat = measure_start + note_start;
                            let (tie_start, tie_stop) = tie_types(element);
                            let (fermata, breath, slur_start, slur_end, ornament, arpeggio, tremolo, gliss_start, gliss_end, fingering, let_ring, string_number) =
                                notation_flags(element);
                            let key = (pitch, voice);
                            let mut merged = false;
                            if tie_stop && !grace {
                                if let Some(index) = tied_notes.get(&key).copied() {
                                    let previous = &mut notes[index];
                                    if (previous.start_beat + previous.length_beats - start_beat)
                                        .abs()
                                        < 0.0001
                                    {
                                        previous.length_beats += length;
                                        if !tie_start {
                                            tied_notes.remove(&key);
                                        }
                                        merged = true;
                                    }
                                }
                            }
                            if !merged {
                                if notes.len() >= MAX_NOTES {
                                    return Err("MusicXML note count exceeds 1,000,000".into());
                                }
                                // Batch 500: consume pending wedge
                                // roles (stop wins over start when
                                // both land here). Tie-merged notes
                                // never reach this branch, so they
                                // do not consume wedges (declared).
                                let hairpin = if let Some(end) = pending_hairpin_stop.take() {
                                    pending_hairpin_start = None;
                                    end
                                } else {
                                    pending_hairpin_start.take().unwrap_or(0)
                                };
                                let ottava = if let Some(end) = pending_ottava_stop.take() {
                                    pending_ottava_start = None;
                                    end
                                } else {
                                    pending_ottava_start.take().unwrap_or(0)
                                };
                                notes.push(MusicXmlNote {
                                    start_beat,
                                    length_beats: length,
                                    pitch,
                                    velocity: read_velocity(element, current_dynamic),
                                    voice,
                                    lyric: read_note_text(element),
                                    grace,
                                    hairpin,
                                    fermata,
                                    volta: volta_open,
                                    breath,
                                    slur_start,
                                    slur_end,
                                    ottava,
                                    ornament,
                                    arpeggio,
                                    tremolo,
                                    gliss_start,
                                    gliss_end,
                                    cue,
                                    harmonic,
                                    fingering,
                                    let_ring,
                                    slash_head,
                                    string_number,
                                    parenthesized,
                                    stem_up,
                                });
                                if grace {
                                    let index = notes.len() - 1;
                                    if chord {
                                        match pending_grace_groups.last_mut() {
                                            Some(group) => group.push(index),
                                            None => pending_grace_groups.push(vec![index]),
                                        }
                                    } else {
                                        pending_grace_groups.push(vec![index]);
                                    }
                                }
                                if tie_start && !grace {
                                    tied_notes.insert(key, notes.len() - 1);
                                }
                            }
                        }
                        if !chord && !grace {
                            cursor += length;
                        }
                    }
                    _ => {}
                }
            }
            // Graces still pending at the barline end at the final
            // cursor (they steal from no following note here).
            flush_pending_graces!();
            let implicit = measure.attribute("implicit") == Some("yes");
            let meter_beats = numerator as f64 * 4.0 / denominator as f64;
            let measure_length = if implicit {
                measure_extent
            } else {
                meter_beats.max(measure_extent)
            };
            // Batch 571: close the repeat range at this
            // measure's end barline (from beat 0 when no
            // forward repeat preceded it).
            if pending_repeat_backward {
                let start = pending_repeat_forward.unwrap_or(0.0);
                let end = measure_start + measure_length;
                if end > start {
                    if score_repeat_range.is_none() {
                        score_repeat_range = Some((start, end));
                    }
                    score_repeat_ranges.push((start, end));
                }
                pending_repeat_forward = None;
            }
            measure_start += measure_length;
            if measure_start > MAX_SCORE_BEATS {
                return Err("MusicXML score exceeds the project timeline limit".into());
            }
        }
        if part_index == 0 {
            score_time_signatures = part_time_signatures;
            score_tempo_events = part_tempo_events;
        }
        notes.sort_by(|a, b| {
            a.start_beat
                .total_cmp(&b.start_beat)
                .then(a.pitch.cmp(&b.pitch))
        });
        parts.push(MusicXmlPart {
            name: part_name,
            notes,
        });
    }
    if parts.iter().all(|part| part.notes.is_empty()) {
        return Err("MusicXML contains no pitched notes".into());
    }
    score_tempo_events.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    score_tempo_events.dedup_by(|a, b| (a.beat - b.beat).abs() < 0.000001);
    score_chord_events.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    Ok(MusicXmlScore {
        title,
        parts,
        time_signatures: score_time_signatures,
        tempo_events: score_tempo_events,
        key_signature_events: score_key_signature_events,
        chord_events: score_chord_events,
        repeat_range: score_repeat_range,
        repeat_ranges: score_repeat_ranges,
    })
}

/// Extracts the score XML from compressed MusicXML (`.mxl`, a ZIP
/// container). The rootfile named by `META-INF/container.xml` wins;
/// without a usable container entry the first non-`META-INF`
/// `.xml`/`.musicxml` entry is used. Only the chosen entry is read,
/// capped at the same 64 MiB ceiling as plain XML.
fn extract_mxl_xml(bytes: &[u8]) -> Result<String, String> {
    use std::io::Read as _;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|error| format!("invalid compressed MusicXML (.mxl): {error}"))?;
    let container_rootfile =
        archive
            .by_name("META-INF/container.xml")
            .ok()
            .and_then(|mut entry| {
                let mut text = String::new();
                entry.read_to_string(&mut text).ok()?;
                let document = Document::parse(&text).ok()?;
                document
                    .descendants()
                    .find(|node| node.is_element() && node.tag_name().name() == "rootfile")
                    .and_then(|node| node.attribute("full-path"))
                    .map(str::to_owned)
            });
    let entry_name = container_rootfile
        .filter(|name| archive.by_name(name).is_ok())
        .or_else(|| {
            (0..archive.len()).find_map(|index| {
                let entry = archive.by_index(index).ok()?;
                let name = entry.name().ok()?.into_owned();
                let lower = name.to_ascii_lowercase();
                (!lower.starts_with("meta-inf/")
                    && (lower.ends_with(".xml") || lower.ends_with(".musicxml")))
                .then_some(name)
            })
        })
        .ok_or_else(|| "compressed MusicXML (.mxl) contains no score XML entry".to_owned())?;
    let mut entry = archive
        .by_name(&entry_name)
        .map_err(|error| format!("could not open MusicXML entry {entry_name}: {error}"))?;
    if entry.size() > MAX_XML_BYTES as u64 {
        return Err("MusicXML must be between 1 byte and 64 MiB".into());
    }
    let mut xml = String::new();
    entry
        .take(MAX_XML_BYTES as u64 + 1)
        .read_to_string(&mut xml)
        .map_err(|error| format!("could not read MusicXML entry {entry_name}: {error}"))?;
    Ok(xml)
}

/// Parses MusicXML from either plain XML text or a compressed `.mxl`
/// ZIP container (detected by the ZIP signature, not the filename).
pub fn parse_musicxml_bytes(bytes: &[u8]) -> Result<MusicXmlScore, String> {
    if bytes.is_empty() || bytes.len() > MAX_XML_BYTES {
        return Err("MusicXML must be between 1 byte and 64 MiB".into());
    }
    if bytes.starts_with(b"PK\x03\x04") {
        let xml = extract_mxl_xml(bytes)?;
        parse_musicxml(&xml)
    } else {
        let xml =
            std::str::from_utf8(bytes).map_err(|_| "MusicXML is not valid UTF-8".to_owned())?;
        parse_musicxml(xml)
    }
}

pub fn read_musicxml(path: &Path) -> Result<MusicXmlScore, String> {
    let metadata =
        fs::metadata(path).map_err(|error| format!("could not inspect MusicXML: {error}"))?;
    if metadata.len() == 0 || metadata.len() > MAX_XML_BYTES as u64 {
        return Err("MusicXML must be between 1 byte and 64 MiB".into());
    }
    let bytes = fs::read(path).map_err(|error| format!("could not read MusicXML: {error}"))?;
    parse_musicxml_bytes(&bytes)
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn musicxml_type(beats: f64) -> (&'static str, usize) {
    const TYPES: &[(f64, &str, usize)] = &[
        (8.0, "breve", 0),
        (7.0, "whole", 2),
        (6.0, "whole", 1),
        (4.0, "whole", 0),
        (3.5, "half", 2),
        (3.0, "half", 1),
        (2.0, "half", 0),
        (1.75, "quarter", 2),
        (1.5, "quarter", 1),
        (1.0, "quarter", 0),
        (0.875, "eighth", 2),
        (0.75, "eighth", 1),
        (0.5, "eighth", 0),
        (0.4375, "16th", 2),
        (0.375, "16th", 1),
        (0.25, "16th", 0),
        (0.21875, "32nd", 2),
        (0.1875, "32nd", 1),
        (0.125, "32nd", 0),
        (0.109375, "64th", 2),
        (0.09375, "64th", 1),
        (0.0625, "64th", 0),
        (0.03125, "128th", 0),
    ];
    TYPES
        .iter()
        .find(|(value, _, _)| (beats - *value).abs() < 0.002)
        .map(|(_, kind, dots)| (*kind, *dots))
        .unwrap_or_else(|| {
            let kind = if beats >= 4.0 {
                "whole"
            } else if beats >= 2.0 {
                "half"
            } else if beats >= 1.0 {
                "quarter"
            } else if beats >= 0.5 {
                "eighth"
            } else if beats >= 0.25 {
                "16th"
            } else if beats >= 0.125 {
                "32nd"
            } else if beats >= 0.0625 {
                "64th"
            } else {
                "128th"
            };
            (kind, 0)
        })
}
