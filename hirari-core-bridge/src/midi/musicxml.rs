//! MusicXML note and meter interchange for the canonical MIDI timeline.

use crate::project_contracts::{KeySignatureContract, KeySignatureMode};
use roxmltree::{Document, Node};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

const MAX_XML_BYTES: usize = 64 * 1024 * 1024;
const MAX_PARTS: usize = 256;
const MAX_NOTES: usize = 1_000_000;
const MAX_SCORE_BEATS: f64 = 1_000_000.0;

#[derive(Clone, Debug, PartialEq)]
pub struct MusicXmlNote {
    pub start_beat: f64,
    pub length_beats: f64,
    pub pitch: u8,
    pub velocity: u8,
    pub voice: u8,
    pub lyric: String,
    /// `<grace/>` present on the source note (batch 456). Import
    /// applies steal semantics (batch 470): the grace occupies
    /// the span immediately BEFORE the following main note's
    /// onset and never advances the file cursor, so authored
    /// grace+main positions round-trip through export (which
    /// writes grace duration 0) unchanged.
    pub grace: bool,
    /// Hairpin span role from `<wedge>` directions (batch 500):
    /// 0 = none, 1/2 = crescendo start/end, 3/4 = decrescendo
    /// start/end (the contract's codes).
    pub hairpin: u8,
    /// Notation flags from `<notations>` (batch 501): fermata
    /// present, breath-mark present, slur start/stop present.
    /// Placement/type attributes are not read (the score painter
    /// derives sides from stem direction, like its own marks).
    pub fermata: bool,
    /// Volta ending role from `<ending>` directions (batch 568):
    /// 0 = none, 1 = first ending, 2 = second ending (the
    /// contract's codes).
    pub volta: u8,
    pub breath: bool,
    pub slur_start: bool,
    pub slur_end: bool,
    /// Ottava span role from `<octave-change>` directions
    /// (batch 503): 0 = none, 1/2 = up start/stop, 3/4 = down
    /// start/stop (the contract's codes).
    pub ottava: u8,
    /// Ornament mark from `<ornaments>` notations (batch 512):
    /// 0 none, 1 trill-mark, 2 turn, 3 inverted-turn,
    /// 4 mordent, 5 inverted-mordent, 6 shake, 7 schleifer
    /// (the contract's codes).
    pub ornament: u8,
    /// Arpeggio mark from `<arpeggiate/>` notations (batch 514).
    pub arpeggio: bool,
    /// Tremolo slash count from `<tremolo>` notations
    /// (batch 516): 0 none, 1..=3 slashes.
    pub tremolo: u8,
    /// Glissando span start/end from `<glissando>` notations
    /// (batch 517).
    pub gliss_start: bool,
    pub gliss_end: bool,
    /// Cue note from the `<cue/>` note element (batch 518).
    pub cue: bool,
    /// Harmonic diamond notehead from `<notehead>diamond`
    /// (batch 519).
    pub harmonic: bool,
    /// Fingering digit from articulations `<fingering>`
    /// (batch 522): 0 none, 1..=5 the suggested finger.
    pub fingering: u8,
    /// Laissez-vibrer mark from `<laissez-vibrer/>` notations
    /// (batch 526).
    pub let_ring: bool,
    /// Slash notehead from `<notehead>slash` (batch 531).
    pub slash_head: bool,
    /// String number from technical `<string>` (batch 532):
    /// 0 none, 1..=6 circled digit.
    pub string_number: u8,
    /// Parenthesized notehead from `<notehead
    /// parentheses="yes">`.
    pub parenthesized: bool,
    /// Stem direction override from `<stem>`:
    /// `Some(true)` = up, `Some(false)` = down, `None` =
    /// auto (the element is absent or reads `none`).
    pub stem_up: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MusicXmlPart {
    pub name: String,
    pub notes: Vec<MusicXmlNote>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MusicXmlTimeSignature {
    pub beat: f64,
    pub numerator: u8,
    pub denominator: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MusicXmlTempoEvent {
    pub beat: f64,
    pub bpm: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MusicXmlScore {
    pub title: String,
    pub parts: Vec<MusicXmlPart>,
    pub time_signatures: Vec<MusicXmlTimeSignature>,
    pub tempo_events: Vec<MusicXmlTempoEvent>,
    /// Key-signature timeline from part 0 (batches 465/478): one
    /// event per actual signature change at its measure start,
    /// in beat order. Empty when the file declares no key.
    pub key_signature_events: Vec<crate::project_contracts::KeySignatureEventContract>,
    /// Chord symbols from `<harmony>` elements (batch 505), in
    /// beat order across all parts.
    pub chord_events: Vec<MusicXmlChordEvent>,
    /// Repeat range from `<barline><repeat>` elements (batch
    /// 571): the first complete forward/backward pair from
    /// part 0 as `(start_beat, end_beat)`; a backward repeat
    /// without a forward reads from beat 0. `None` when the
    /// file declares no complete pair.
    pub repeat_range: Option<(f64, f64)>,
    /// Every complete repeat pair from part 0 (batch 589), in
    /// file order; `repeat_range` is the first of these.
    pub repeat_ranges: Vec<(f64, f64)>,
}

/// One chord symbol (batch 505): `root` is a pitch class
/// (0..=11), `intervals` the semitone offsets from the root.
#[derive(Clone, Debug, PartialEq)]
pub struct MusicXmlChordEvent {
    pub beat: f64,
    pub root: u8,
    pub intervals: Vec<u8>,
    /// Synthesized display name on import (root step/alter +
    /// kind suffix); unused on export (kind derives from
    /// intervals — declared).
    pub name: String,
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|candidate| candidate.is_element() && candidate.tag_name().name() == name)
}

fn child_text<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<&'a str> {
    child(node, name)?.text().map(str::trim)
}

/// Written length (in quarter-note beats) of a grace note whose
/// `<duration>` is absent/zero, derived from its `<type>`
/// (batch 470): grace notes steal time, so many writers omit
/// the duration entirely. Dots scale by 1.5 per dot (declared
/// simplification: at most the written dots are honored).
fn grace_type_length_beats(note: Node<'_, '_>) -> f64 {
    let base = match child_text(note, "type") {
        Some("whole") => 4.0,
        Some("half") => 2.0,
        Some("quarter") => 1.0,
        Some("16th") => 0.25,
        Some("32nd") => 0.125,
        _ => 0.5,
    };
    let dots = note
        .children()
        .filter(|candidate| candidate.is_element() && candidate.tag_name().name() == "dot")
        .count();
    let mut scale = 1.0;
    let mut step = 0.5;
    for _ in 0..dots {
        scale += step;
        step /= 2.0;
    }
    base * scale
}

fn parse_meter(attributes: Node<'_, '_>) -> Option<(u8, u8)> {
    let time = child(attributes, "time")?;
    let numerator = child_text(time, "beats")?
        .split('+')
        .map(str::trim)
        .map(str::parse::<u16>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?
        .into_iter()
        .sum::<u16>();
    let denominator = child_text(time, "beat-type")?.parse::<u16>().ok()?;
    if numerator == 0 || numerator > 32 || !matches!(denominator, 1 | 2 | 4 | 8 | 16 | 32) {
        return None;
    }
    Some((numerator as u8, denominator as u8))
}

fn pitch_from_node(pitch: Node<'_, '_>) -> Option<u8> {
    let step = child_text(pitch, "step")?;
    let natural = match step {
        "C" => 0i32,
        "D" => 2,
        "E" => 4,
        "F" => 5,
        "G" => 7,
        "A" => 9,
        "B" => 11,
        _ => return None,
    };
    let alter = child_text(pitch, "alter")
        .unwrap_or("0")
        .parse::<i32>()
        .ok()?;
    if !(-2..=2).contains(&alter) {
        return None;
    }
    let octave = child_text(pitch, "octave")?.parse::<i32>().ok()?;
    u8::try_from((octave + 1) * 12 + natural + alter)
        .ok()
        .filter(|pitch| *pitch <= 127)
}

fn unpitched_display_pitch(note: Node<'_, '_>) -> Option<u8> {
    let step = child_text(note, "display-step")?;
    let natural = match step {
        "C" => 0i32,
        "D" => 2,
        "E" => 4,
        "F" => 5,
        "G" => 7,
        "A" => 9,
        "B" => 11,
        _ => return None,
    };
    let octave = child_text(note, "display-octave")?.parse::<i32>().ok()?;
    u8::try_from((octave + 1) * 12 + natural)
        .ok()
        .filter(|pitch| *pitch <= 127)
}

fn read_note_text(note: Node<'_, '_>) -> String {
    note.children()
        .filter(|node| node.is_element() && node.tag_name().name() == "lyric")
        .find_map(|lyric| child_text(lyric, "text"))
        .unwrap_or_default()
        .chars()
        .filter(|character| !character.is_control() || *character == '\n')
        .take(1024)
        .collect()
}

/// Standard dynamic markings mapped to playback velocities. Values
/// are distinct (except `fp`, kept for import compatibility) so the
/// reverse lookup can emit a marking for an exact-velocity note.
const DYNAMIC_VELOCITIES: &[(&str, u8)] = &[
    ("pppp", 8),
    ("ppp", 20),
    ("pp", 36),
    ("p", 52),
    ("mp", 68),
    ("mf", 84),
    ("f", 100),
    ("ff", 114),
    ("fff", 124),
    ("ffff", 127),
    ("sf", 92),
    ("sfz", 108),
    ("fp", 100),
];

fn dynamic_velocity(marking: &str) -> Option<u8> {
    DYNAMIC_VELOCITIES
        .iter()
        .find(|(name, _)| *name == marking)
        .map(|(_, velocity)| *velocity)
}

fn velocity_dynamic(velocity: u8) -> Option<&'static str> {
    DYNAMIC_VELOCITIES
        .iter()
        .find(|(_, value)| *value == velocity)
        .map(|(name, _)| *name)
}

/// The `<ending>` number/type of a direction (batch 568):
/// `(number, type)` with number clamped to 0..=2 (first digit
/// of the attribute; combined numbers like "1, 2" read as
/// their first ending — declared).
fn direction_ending<'input>(direction: Node<'input, '_>) -> Option<(u8, &'input str)> {
    let ending = child(child(direction, "direction-type")?, "ending")?;
    let number = ending
        .attribute("number")
        .and_then(|value| value.trim().chars().next())
        .and_then(|c| c.to_digit(10))
        .unwrap_or(0) as u8;
    Some((number.min(2), ending.attribute("type")?))
}

/// The `<wedge>` type of a direction, if any (batch 500):
/// `crescendo` / `decrescendo` / `stop`.
fn direction_wedge_type<'input>(direction: Node<'input, '_>) -> Option<&'input str> {
    let wedge = child(child(direction, "direction-type")?, "wedge")?;
    wedge.attribute("type")
}

/// The `<octave-change>` type of a direction, if any
/// (batch 503): `up` / `down` / `stop` (compound
/// up-octave-down forms are not read — declared).
fn direction_octave_change_type<'input>(
    direction: Node<'input, '_>,
) -> Option<&'input str> {
    let octave_change = child(child(direction, "direction-type")?, "octave-change")?;
    octave_change.attribute("type")
}

/// Semitone base of a diatonic degree (1-based, wraps by
/// octave): degree 1 -> 0, 2 -> 2, ..., 8 -> 12, 9 -> 14.
fn degree_semitone(degree: u8, alter: i32) -> Option<i32> {
    if degree == 0 || degree > 22 {
        return None;
    }
    let d = i32::from(degree - 1);
    let base = (d / 7) * 12 + [0, 2, 4, 5, 7, 9, 11][(d % 7) as usize];
    let semitone = base + alter;
    (0..=48).contains(&semitone).then_some(semitone)
}

/// Base chord intervals for a MusicXML harmony kind
/// (batch 505 import table; unknown kinds read as a bare
/// root and rely on `<degree>` elements — declared).
fn harmony_kind_intervals(kind: &str) -> Vec<u8> {
    let base: &[u8] = match kind {
        "major" => &[0, 4, 7],
        "minor" => &[0, 3, 7],
        "augmented" => &[0, 4, 8],
        "diminished" => &[0, 3, 6],
        "dominant" | "major-minor" => &[0, 4, 7, 10],
        "major-seventh" => &[0, 4, 7, 11],
        "minor-seventh" => &[0, 3, 7, 10],
        "diminished-seventh" => &[0, 3, 6, 9],
        "augmented-seventh" => &[0, 4, 8, 10],
        "half-diminished" => &[0, 3, 6, 10],
        "minor-major" => &[0, 3, 7, 11],
        "major-sixth" => &[0, 4, 7, 9],
        "minor-sixth" => &[0, 3, 7, 9],
        "dominant-ninth" => &[0, 4, 7, 10, 14],
        "major-ninth" => &[0, 4, 7, 11, 14],
        "minor-ninth" => &[0, 3, 7, 10, 14],
        "suspended-fourth" => &[0, 5, 7],
        "suspended-second" => &[0, 2, 7],
        "power" => &[0, 7],
        _ => &[0],
    };
    base.to_vec()
}

/// Name suffix for a harmony kind on import (batch 505).
fn harmony_kind_suffix(kind: &str) -> &'static str {
    match kind {
        "minor" => "m",
        "augmented" => "aug",
        "diminished" => "dim",
        "dominant" | "major-minor" => "7",
        "major-seventh" => "maj7",
        "minor-seventh" => "m7",
        "diminished-seventh" => "dim7",
        "augmented-seventh" => "aug7",
        "half-diminished" => "m7b5",
        "minor-major" => "mmaj7",
        "major-sixth" => "6",
        "minor-sixth" => "m6",
        "dominant-ninth" => "9",
        "major-ninth" => "maj9",
        "minor-ninth" => "m9",
        "suspended-fourth" => "sus4",
        "suspended-second" => "sus2",
        "power" => "5",
        _ => "",
    }
}

/// Parses one `<harmony>` element at `beat` (batch 505).
/// Rootless harmonies (numeral/function forms) are skipped
/// (declared); `<degree>` elements adjust the kind's base
/// intervals (add/alter by computed semitone).
fn harmony_chord_event(element: Node<'_, '_>, beat: f64) -> Option<MusicXmlChordEvent> {
    if !beat.is_finite() || beat < 0.0 || beat > MAX_SCORE_BEATS {
        return None;
    }
    let root = child(element, "root")?;
    let step_name = child_text(root, "root-step")?;
    let step_base = match step_name.trim() {
        "C" => 0,
        "D" => 2,
        "E" => 4,
        "F" => 5,
        "G" => 7,
        "A" => 9,
        "B" => 11,
        _ => return None,
    };
    let alter: i32 = child_text(root, "root-alter")
        .and_then(|value| value.trim().parse::<f64>().ok())
        .map(|value| value.round() as i32)
        .unwrap_or(0)
        .clamp(-2, 2);
    let root_pc = (step_base + alter).rem_euclid(12) as u8;
    let kind = child_text(element, "kind").unwrap_or_default();
    let kind = kind.trim();
    let mut intervals = harmony_kind_intervals(kind);
    for degree in element
        .children()
        .filter(|node| node.is_element() && node.tag_name().name() == "degree")
    {
        let degree_number = child_text(degree, "degree-value")
            .and_then(|value| value.trim().parse::<u8>().ok())?;
        let degree_alter: i32 = child_text(degree, "degree-alter")
            .and_then(|value| value.trim().parse::<f64>().ok())
            .map(|value| value.round() as i32)
            .unwrap_or(0)
            .clamp(-2, 2);
        let degree_type = child_text(degree, "degree-type")
            .map(|value| value.trim().to_owned())
            .unwrap_or_default();
        let Some(semitone) = degree_semitone(degree_number, degree_alter) else {
            continue;
        };
        let value = semitone as u8;
        match degree_type.as_str() {
            // "alter" rewrites the nearest base tone a semitone
            // step away: drop the unaltered degree tone if the
            // degree is in the base set, then add the new one.
            "alter" => {
                if let Some(unaltered) = degree_semitone(degree_number, 0) {
                    intervals.retain(|interval| *interval != unaltered as u8);
                }
                if !intervals.contains(&value) {
                    intervals.push(value);
                }
            }
            "subtract" => intervals.retain(|interval| *interval != value),
            _ => {
                if !intervals.contains(&value) {
                    intervals.push(value);
                }
            }
        }
    }
    intervals.sort_unstable();
    intervals.dedup();
    if !intervals.contains(&0) {
        intervals.insert(0, 0);
    }
    let alter_suffix = match alter {
        1 => "#",
        -1 => "b",
        2 => "x",
        -2 => "bb",
        _ => "",
    };
    let name = format!(
        "{}{}{}",
        step_name.trim(),
        alter_suffix,
        harmony_kind_suffix(kind)
    );
    Some(MusicXmlChordEvent {
        beat,
        root: root_pc,
        intervals,
        name,
    })
}

fn direction_dynamic_velocity(direction: Node<'_, '_>) -> Option<u8> {
    let dynamics = child(child(direction, "direction-type")?, "dynamics")?;
    dynamics
        .children()
        .filter(|node| node.is_element())
        .find_map(|node| dynamic_velocity(node.tag_name().name()))
}

fn explicit_velocity(note: Node<'_, '_>) -> Option<u8> {
    let standard_extension = child(note, "velocity")
        .and_then(|node| node.text())
        .and_then(|value| value.trim().parse::<u16>().ok());
    let play_extension = child(note, "play").and_then(|play| {
        play.children()
            .find(|node| {
                node.is_element()
                    && node.tag_name().name() == "other-play"
                    && node.attribute("type") == Some("velocity")
            })
            .and_then(|node| node.text())
            .and_then(|value| value.trim().parse::<u16>().ok())
    });
    standard_extension
        .or(play_extension)
        .map(|value| value.clamp(1, 127) as u8)
}

fn read_velocity(note: Node<'_, '_>, dynamic: Option<u8>) -> u8 {
    // An explicit per-note velocity always wins; otherwise the
    // prevailing dynamic marking applies; the historical default is
    // 96 when neither is present.
    explicit_velocity(note).or(dynamic).unwrap_or(96)
}

fn tie_types(note: Node<'_, '_>) -> (bool, bool) {
    let mut starts = false;
    let mut stops = false;
    for element in note.children().filter(|node| node.is_element()) {
        match (element.tag_name().name(), element.attribute("type")) {
            ("tie", Some("start")) => starts = true,
            ("tie", Some("stop")) => stops = true,
            ("notations", _) => {
                for tied in element
                    .children()
                    .filter(|node| node.is_element() && node.tag_name().name() == "tied")
                {
                    match tied.attribute("type") {
                        Some("start") => starts = true,
                        Some("stop") => stops = true,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    (starts, stops)
}

/// Notation flags of a note element (batches 501/512/514/516/517):
/// `(fermata, breath, slur_start, slur_end, ornament,
/// arpeggio, tremolo, gliss_start, gliss_end)` from its
/// `<notations>` children. Breath marks live under
/// `<articulations>`, ornaments under `<ornaments>`; slur and
/// glissando start/stop read the `type` attribute. Placement
/// attributes are ignored (declared); unknown ornament
/// elements read as none (declared).
/// Tremolo: `type="single"` reads its slash-count text
/// (default 1), `double` reads 2, start/stop read none.
fn notation_flags(
    note: Node<'_, '_>,
) -> (bool, bool, bool, bool, u8, bool, u8, bool, bool, u8, bool, u8) {
    let (mut fermata, mut breath, mut slur_start, mut slur_end, mut ornament, mut arpeggio, mut tremolo, mut gliss_start, mut gliss_end, mut fingering, mut let_ring, mut string_number) =
        (false, false, false, false, 0u8, false, 0u8, false, false, 0u8, false, 0u8);
    let Some(notations) = child(note, "notations") else {
        return (fermata, breath, slur_start, slur_end, ornament, arpeggio, tremolo, gliss_start, gliss_end, fingering, let_ring, string_number);
    };
    for element in notations.children().filter(|node| node.is_element()) {
        match element.tag_name().name() {
            "fermata" => fermata = true,
            "laissez-vibrer" => let_ring = true,
            "technical" => {
                for child in element.children().filter(|node| node.is_element()) {
                    if child.tag_name().name() == "string" && string_number == 0 {
                        string_number = child
                            .text()
                            .and_then(|value| value.trim().parse::<u8>().ok())
                            .map(|digit| digit.clamp(1, 6))
                            .unwrap_or(0);
                    }
                }
            }
            "slur" => match element.attribute("type") {
                Some("start") => slur_start = true,
                Some("stop") => slur_end = true,
                _ => {}
            },
            "glissando" => match element.attribute("type") {
                Some("start") => gliss_start = true,
                Some("stop") => gliss_end = true,
                _ => {}
            },
            "articulations" => {
                for child in element.children().filter(|node| node.is_element()) {
                    match child.tag_name().name() {
                        "breath-mark" => breath = true,
                        // Batch 522: first fingering wins.
                        "fingering" if fingering == 0 => {
                            fingering = child
                                .text()
                                .and_then(|value| value.trim().parse::<u8>().ok())
                                .map(|digit| digit.clamp(1, 5))
                                .unwrap_or(0);
                        }
                        _ => {}
                    }
                }
            }
            "arpeggiate" => arpeggio = true,
            "tremolo" => {
                tremolo = match element.attribute("type") {
                    Some("single") => element
                        .text()
                        .and_then(|value| value.trim().parse::<u8>().ok())
                        .map(|count| count.clamp(1, 3))
                        .unwrap_or(1),
                    Some("double") => 2,
                    _ => 0,
                };
            }
            "ornaments" => {
                for child in element.children().filter(|node| node.is_element()) {
                    let code = match child.tag_name().name() {
                        "trill-mark" => 1,
                        "turn" => 2,
                        "inverted-turn" => 3,
                        "mordent" => 4,
                        "inverted-mordent" => 5,
                        "shake" => 6,
                        "schleifer" => 7,
                        _ => 0,
                    };
                    if code != 0 {
                        ornament = code;
                    }
                }
            }
            _ => {}
        }
    }
    (fermata, breath, slur_start, slur_end, ornament, arpeggio, tremolo, gliss_start, gliss_end, fingering, let_ring, string_number)
}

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

/// Exports as compressed MusicXML (`.mxl`): a deterministic ZIP
/// with a stored `mimetype` entry, `META-INF/container.xml` naming
/// `score.xml` as the rootfile, and the score XML produced by
/// [`export_musicxml`]. Timestamps are pinned to the DOS epoch so
/// re-exporting an unchanged score yields identical bytes.
pub fn export_musicxml_mxl(
    parts: &[MusicXmlExportPart],
    time_signatures: &[MusicXmlTimeSignature],
    tempo_events: &[MusicXmlExportTempoEvent],
    title: &str,
    key_signature_events: &[crate::project_contracts::KeySignatureEventContract],
    fallback_key_signature: &KeySignatureContract,
    chord_events: &[MusicXmlChordEvent],
) -> Result<Vec<u8>, String> {
    export_musicxml_mxl_inner(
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

/// Compressed twin of [`export_musicxml_with_repeat`] (batch 571).
#[allow(clippy::too_many_arguments)]
pub fn export_musicxml_mxl_with_repeat(
    parts: &[MusicXmlExportPart],
    time_signatures: &[MusicXmlTimeSignature],
    tempo_events: &[MusicXmlExportTempoEvent],
    title: &str,
    key_signature_events: &[crate::project_contracts::KeySignatureEventContract],
    fallback_key_signature: &KeySignatureContract,
    chord_events: &[MusicXmlChordEvent],
    repeat_ranges: &[(f64, f64)],
) -> Result<Vec<u8>, String> {
    export_musicxml_mxl_inner(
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
fn export_musicxml_mxl_inner(
    parts: &[MusicXmlExportPart],
    time_signatures: &[MusicXmlTimeSignature],
    tempo_events: &[MusicXmlExportTempoEvent],
    title: &str,
    key_signature_events: &[crate::project_contracts::KeySignatureEventContract],
    fallback_key_signature: &KeySignatureContract,
    chord_events: &[MusicXmlChordEvent],
    repeat_ranges: &[(f64, f64)],
) -> Result<Vec<u8>, String> {
    use std::io::Write as _;
    let xml = export_musicxml_inner(
        parts,
        time_signatures,
        tempo_events,
        title,
        key_signature_events,
        fallback_key_signature,
        chord_events,
        repeat_ranges,
    )?;
    let container = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<container><rootfiles><rootfile full-path=\"score.xml\" media-type=\"application/vnd.recordare.musicxml+xml\"/></rootfiles></container>\n";
    let cursor = std::io::Cursor::new(Vec::<u8>::new());
    let mut archive = zip::ZipWriter::new(cursor);
    let options = zip::write::SimpleFileOptions::default()
        .last_modified_time(crate::project_archive::fixed_zip_time());
    let stored = options.compression_method(zip::CompressionMethod::Stored);
    let deflated = options.compression_method(zip::CompressionMethod::Deflated);
    archive
        .start_file("mimetype", stored)
        .map_err(|error| format!("could not write .mxl mimetype entry: {error}"))?;
    archive
        .write_all(b"application/vnd.recordare.musicxml+xml")
        .map_err(|error| format!("could not write .mxl mimetype entry: {error}"))?;
    archive
        .start_file("META-INF/container.xml", deflated)
        .map_err(|error| format!("could not write .mxl container entry: {error}"))?;
    archive
        .write_all(container.as_bytes())
        .map_err(|error| format!("could not write .mxl container entry: {error}"))?;
    archive
        .start_file("score.xml", deflated)
        .map_err(|error| format!("could not write .mxl score entry: {error}"))?;
    archive
        .write_all(xml.as_bytes())
        .map_err(|error| format!("could not write .mxl score entry: {error}"))?;
    let cursor = archive
        .finish()
        .map_err(|error| format!("could not finish .mxl archive: {error}"))?;
    Ok(cursor.into_inner())
}

pub fn write_musicxml(path: &Path, xml: &str) -> Result<(), String> {
    if path.as_os_str().is_empty() || xml.len() > MAX_XML_BYTES {
        return Err("MusicXML output path or document is invalid".into());
    }
    fs::write(path, xml).map_err(|error| format!("could not write MusicXML: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn export_part() -> Vec<MusicXmlExportPart> {
        vec![MusicXmlExportPart {
            name: "Piano".to_owned(),
            notes: vec![
                MusicXmlExportNote {
                    start_beat: 0.0,
                    length_beats: 1.0,
                    pitch: 60,
                    velocity: 84,
                    voice: 0,
                    lyric: "la".to_owned(),
                    grace: false,
                    hairpin: 0,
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
                    stem_up: None,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                },
                MusicXmlExportNote {
                    start_beat: 1.0,
                    length_beats: 1.0,
                    pitch: 64,
                    velocity: 100,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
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
                    stem_up: None,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                },
                MusicXmlExportNote {
                    start_beat: 2.0,
                    length_beats: 2.0,
                    pitch: 67,
                    velocity: 52,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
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
                    stem_up: None,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                },
            ],
        }]
    }

    fn assert_round_tripped(score: &MusicXmlScore) {
        assert_eq!(score.parts.len(), 1);
        let notes = &score.parts[0].notes;
        assert_eq!(notes.len(), 3);
        assert_eq!(
            notes
                .iter()
                .map(|note| (note.pitch, note.velocity))
                .collect::<Vec<_>>(),
            vec![(60, 84), (64, 100), (67, 52)]
        );
        assert_eq!(notes[0].lyric, "la");
        assert!((notes[2].start_beat - 2.0).abs() < 1e-9);
        assert!((notes[2].length_beats - 2.0).abs() < 1e-9);
    }

    #[test]
    fn key_signature_round_trips_through_export_and_parse() {
        // Batches 465/478: the timeline exports into measure
        // attributes (first measure always, later changes at
        // their bars) and parses back as score events.
        let ev = |beat: f64, fifths: i8, minor: bool| {
            crate::project_contracts::KeySignatureEventContract { beat, fifths, minor }
        };
        let xml = export_musicxml(
            &export_part(),
            &[],
            &[],
            "Round Trip",
            &[ev(0.0, 2, true)],
            &KeySignatureContract::default(),
        &[])
        .unwrap();
        assert!(
            xml.contains("<key><fifths>2</fifths><mode>minor</mode></key>"),
            "key must export in the first attributes: {xml}"
        );
        let score = parse_musicxml(&xml).unwrap();
        assert_eq!(score.key_signature_events, vec![ev(0.0, 2, true)]);
        // The default export still declares C major explicitly,
        // which parses back as a beat-0 event.
        let xml = export_musicxml(
            &export_part(),
            &[],
            &[],
            "Round Trip",
            &[],
            &KeySignatureContract::default(),
        &[])
        .unwrap();
        assert!(xml.contains("<fifths>0</fifths>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        assert_eq!(score.key_signature_events, vec![ev(0.0, 0, false)]);
        // Mid-score change: G major at 0, Eb major at beat 4
        // (second bar) — both emit, both parse back.
        let parts = vec![MusicXmlExportPart {
            name: "Piano".to_owned(),
            notes: vec![
                MusicXmlExportNote {
                    start_beat: 0.0,
                    length_beats: 1.0,
                    pitch: 60,
                    velocity: 90,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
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
                    stem_up: None,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                },
                MusicXmlExportNote {
                    start_beat: 5.0,
                    length_beats: 1.0,
                    pitch: 62,
                    velocity: 90,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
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
                    stem_up: None,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                },
            ],
        }];
        let events = [ev(0.0, 1, false), ev(4.0, -3, false)];
        let xml = export_musicxml(
            &parts,
            &[],
            &[],
            "Key Change",
            &events,
            &KeySignatureContract::default(),
        &[])
        .unwrap();
        assert!(xml.contains("<key><fifths>1</fifths>"), "{xml}");
        assert!(xml.contains("<key><fifths>-3</fifths>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        assert_eq!(score.key_signature_events, events.to_vec());
    }

    #[test]
    fn grace_notes_steal_time_on_import() {
        // Batch 470: graces never advance the cursor; they place
        // ending exactly at the following main onset. D carries a
        // written duration (2 ticks at divisions=4), F carries
        // none (type-derived 16th length).
        let xml = r#"<score-partwise><part-list><score-part id="P1"><part-name>P</part-name></score-part></part-list><part id="P1"><measure number="1"><attributes><divisions>4</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes><note><pitch><step>C</step><octave>4</octave></pitch><duration>4</duration><type>quarter</type></note><note><grace/><pitch><step>D</step><octave>4</octave></pitch><duration>2</duration><type>eighth</type></note><note><grace/><chord/><pitch><step>E</step><octave>4</octave></pitch><duration>2</duration><type>eighth</type></note><note><grace/><pitch><step>F</step><octave>4</octave></pitch><type>16th</type></note><note><pitch><step>E</step><octave>4</octave></pitch><duration>4</duration><type>quarter</type></note></measure></part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let notes = &score.parts[0].notes;
        let spans: Vec<(u8, f64, f64, bool)> = notes
            .iter()
            .map(|note| (note.pitch, note.start_beat, note.length_beats, note.grace))
            .collect();
        assert_eq!(
            spans,
            vec![
                (60, 0.0, 1.0, false),
                (62, 0.25, 0.5, true),
                (64, 0.25, 0.5, true),
                (65, 0.75, 0.25, true),
                (64, 1.0, 1.0, false),
            ],
            "chord grace shares its group onset; groups stack backwards from the main onset at beat 1: {spans:?}"
        );
    }

    #[test]
    fn grace_round_trip_through_export_is_stable() {
        // Authored grace [0.75,1.0) before the main at 1.0 exports
        // with duration 0 + type sixteenth and re-imports at the
        // same span (steal semantics both ways).
        let parts = vec![MusicXmlExportPart {
            name: "Piano".to_owned(),
            notes: vec![
                MusicXmlExportNote {
                    start_beat: 0.0,
                    length_beats: 1.0,
                    pitch: 64,
                    velocity: 90,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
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
                    stem_up: None,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                },
                MusicXmlExportNote {
                    start_beat: 0.75,
                    length_beats: 0.25,
                    pitch: 62,
                    velocity: 90,
                    voice: 0,
                    lyric: String::new(),
                    grace: true,
                    hairpin: 0,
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
                    stem_up: None,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                },
                MusicXmlExportNote {
                    start_beat: 0.75,
                    length_beats: 0.25,
                    pitch: 65,
                    velocity: 90,
                    voice: 0,
                    lyric: String::new(),
                    grace: true,
                    hairpin: 0,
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
                    stem_up: None,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                },
                MusicXmlExportNote {
                    start_beat: 1.0,
                    length_beats: 1.0,
                    pitch: 67,
                    velocity: 90,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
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
                    stem_up: None,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                },
            ],
        }];
        let xml = export_musicxml(
            &parts,
            &[],
            &[],
            "Grace Trip",
            &[],
            &KeySignatureContract::default(),
        &[])
        .unwrap();
        let grace_at = xml.find("<grace/>").expect("grace element exported");
        assert!(
            xml[grace_at..].contains("<duration>0</duration>"),
            "grace must write duration 0: {}",
            &xml[grace_at..grace_at + 220]
        );
        let score = parse_musicxml(&xml).unwrap();
        let spans: Vec<(u8, f64, f64, bool)> = score.parts[0]
            .notes
            .iter()
            .map(|note| (note.pitch, note.start_beat, note.length_beats, note.grace))
            .collect();
        assert_eq!(
            spans,
            vec![
                (64, 0.0, 1.0, false),
                (62, 0.75, 0.25, true),
                (65, 0.75, 0.25, true),
                (67, 1.0, 1.0, false),
            ],
            "grace chord round trip must be position-stable: {spans:?}"
        );
        assert!(
            xml.contains("<grace/><chord/>"),
            "the second grace mate must carry <chord/>: {xml}"
        );
    }

    #[test]
    fn plain_xml_round_trip_preserves_notes_and_emits_dynamics() {
        let xml = export_musicxml(&export_part(), &[], &[], "Round Trip", &[], &KeySignatureContract::default(), &[]).unwrap();
        // Velocities 84/100/52 map exactly onto mf/f/p markings.
        assert!(xml.contains("<dynamics><mf/></dynamics>"), "{xml}");
        assert!(xml.contains("<dynamics><f/></dynamics>"), "{xml}");
        assert!(xml.contains("<dynamics><p/></dynamics>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        assert_round_tripped(&score);
    }

    #[test]
    fn mxl_round_trip_via_bytes_and_file_and_is_deterministic() {
        let parts = export_part();
        let bytes = export_musicxml_mxl(&parts, &[], &[], "Round Trip", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(bytes.starts_with(b"PK\x03\x04"));
        // Deterministic: fixed timestamps, same input, same bytes.
        let again = export_musicxml_mxl(&parts, &[], &[], "Round Trip", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert_eq!(bytes, again);

        let score = parse_musicxml_bytes(&bytes).unwrap();
        assert_round_tripped(&score);

        let path =
            std::env::temp_dir().join(format!("hirari-musicxml-test-{}.mxl", std::process::id()));
        fs::write(&path, &bytes).unwrap();
        let from_file = read_musicxml(&path).unwrap();
        assert_round_tripped(&from_file);
        let _ = fs::remove_file(&path);

        // Plain XML through the bytes entry point behaves the same.
        let xml = export_musicxml(&parts, &[], &[], "Round Trip", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert_round_tripped(&parse_musicxml_bytes(xml.as_bytes()).unwrap());
    }

    #[test]
    fn dynamics_import_maps_markings_and_explicit_velocity_wins() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<direction><direction-type><dynamics><mf/></dynamics></direction-type></direction>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><velocity>50</velocity><voice>1</voice></note>
<direction><direction-type><dynamics><p/></dynamics></direction-type></direction>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>F</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
<measure number="2">
<note><pitch><step>G</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let velocities: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.velocity)
            .collect();
        // mf=84 for the first note, explicit 50 wins over the prevailing
        // mf, then p=52 from the second direction, persisting into
        // measure 2 (F is still in measure 1 after E; G opens measure 2).
        assert_eq!(velocities, vec![84, 50, 52, 52, 52]);
    }

    #[test]
    fn volta_endings_round_trip_and_plain_notes_emit_none() {
        // Batch 568: first/second ending roles export as
        // <ending> directions (start per span, stop at the
        // span end) and parse back onto every note inside the
        // span; role-free parts emit no ending at all.
        let note = |start_beat: f64, pitch: u8, volta: u8| MusicXmlExportNote {
            start_beat,
            length_beats: 2.0,
            pitch,
            velocity: 84,
            voice: 0,
            lyric: String::new(),
            grace: false,
            hairpin: 0,
            fermata: false,
            volta,
            breath: false,
            slur_start: false,
            slur_end: false,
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
            stem_up: None,
        };
        let parts = vec![MusicXmlExportPart {
            name: "Piano".to_owned(),
            notes: vec![
                note(0.0, 60, 1),
                note(2.0, 62, 0),
                note(4.0, 64, 2),
                note(6.0, 65, 0),
            ],
        }];
        let xml = export_musicxml(
            &parts,
            &[],
            &[],
            "Volta",
            &[],
            &KeySignatureContract::default(),
            &[],
        )
        .unwrap();
        assert!(
            xml.contains("<ending number=\"1\" type=\"start\"/>"),
            "first ending start: {xml}"
        );
        assert!(
            xml.contains("<ending number=\"2\" type=\"start\"/>"),
            "second ending start: {xml}"
        );
        assert_eq!(
            xml.matches("<ending type=\"stop\"/>").count(),
            2,
            "both endings stop exactly once: {xml}"
        );
        let score = parse_musicxml(&xml).unwrap();
        let voltas: Vec<(u8, u8)> = score.parts[0]
            .notes
            .iter()
            .map(|n| (n.pitch, n.volta))
            .collect();
        assert_eq!(
            voltas,
            vec![(60, 1), (62, 1), (64, 2), (65, 2)],
            "span notes carry their ending on re-import: {voltas:?}"
        );

        // Plain export emits no ending elements.
        let plain_parts = vec![MusicXmlExportPart {
            name: "Piano".to_owned(),
            notes: vec![note(0.0, 60, 0)],
        }];
        let plain_xml = export_musicxml(
            &plain_parts,
            &[],
            &[],
            "Plain",
            &[],
            &KeySignatureContract::default(),
            &[],
        )
        .unwrap();
        assert!(!plain_xml.contains("<ending"), "plain: {plain_xml}");

        // Hand-written stop-in-barline form also closes the span.
        let hand = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>P</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<direction><direction-type><ending number="1" type="start"/></direction-type></direction>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
<barline><ending type="stop"/></barline>
</measure>
<measure number="2">
<note><pitch><step>D</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let hand_score = parse_musicxml(hand).unwrap();
        let hand_voltas: Vec<u8> = hand_score.parts[0]
            .notes
            .iter()
            .map(|n| n.volta)
            .collect();
        assert_eq!(hand_voltas, vec![1, 0], "barline stop closes the ending");
    }

    #[test]
    fn repeat_range_round_trips_and_plain_exports_emit_none() {
        // Batch 571: a repeat range exports as forward/backward
        // <repeat> barlines snapped to containing bars and
        // parses back as the same range; plain exports emit
        // nothing and parse to None.
        let note = |start_beat: f64, pitch: u8| MusicXmlExportNote {
            start_beat,
            length_beats: 4.0,
            pitch,
            velocity: 84,
            voice: 0,
            lyric: String::new(),
            grace: false,
            hairpin: 0,
            fermata: false,
            volta: 0,
            breath: false,
            slur_start: false,
            slur_end: false,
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
            stem_up: None,
        };
        let parts = vec![MusicXmlExportPart {
            name: "Piano".to_owned(),
            notes: vec![note(0.0, 60), note(4.0, 62), note(8.0, 64), note(12.0, 65)],
        }];
        let xml = export_musicxml_with_repeat(
            &parts,
            &[],
            &[],
            "Repeat",
            &[],
            &KeySignatureContract::default(),
            &[],
            &[(4.0, 12.0)],
        )
        .unwrap();
        assert!(
            xml.contains("<barline location=\"left\"><repeat direction=\"forward\"/></barline>"),
            "forward repeat at bar 2: {xml}"
        );
        assert!(
            xml.contains("<barline location=\"right\"><repeat direction=\"backward\"/></barline>"),
            "backward repeat at bar 3 end: {xml}"
        );
        let score = parse_musicxml(&xml).unwrap();
        assert_eq!(score.repeat_range, Some((4.0, 12.0)), "range round-trips");

        // Compressed twin carries it too.
        let mxl = export_musicxml_mxl_with_repeat(
            &parts,
            &[],
            &[],
            "Repeat",
            &[],
            &KeySignatureContract::default(),
            &[],
            &[(4.0, 12.0)],
        )
        .unwrap();
        assert_eq!(
            parse_musicxml_bytes(&mxl).unwrap().repeat_range,
            Some((4.0, 12.0))
        );

        // Plain export: no repeat elements, parses to None.
        let plain = export_musicxml(
            &parts,
            &[],
            &[],
            "Plain",
            &[],
            &KeySignatureContract::default(),
            &[],
        )
        .unwrap();
        assert!(!plain.contains("<repeat"), "plain: {plain}");
        assert_eq!(parse_musicxml(&plain).unwrap().repeat_range, None);

        // Invalid ranges are refused.
        assert!(export_musicxml_with_repeat(
            &parts,
            &[],
            &[],
            "Bad",
            &[],
            &KeySignatureContract::default(),
            &[],
            &[(12.0, 4.0)],
        )
        .is_err());
        assert!(export_musicxml_with_repeat(
            &parts,
            &[],
            &[],
            "Bad",
            &[],
            &KeySignatureContract::default(),
            &[],
            &[(-1.0, 4.0)],
        )
        .is_err());

        // Backward-only reads from beat 0 (conventional).
        let hand = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>P</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
<barline location="right"><repeat direction="backward"/></barline>
</measure>
</part></score-partwise>"#;
        assert_eq!(
            parse_musicxml(hand).unwrap().repeat_range,
            Some((0.0, 4.0)),
            "backward-only repeats from the top"
        );

        // Batch 589: every complete pair is collected in order.
        let two_pairs = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>P</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<barline location="left"><repeat direction="forward"/></barline>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
</measure>
<measure number="2">
<note><pitch><step>D</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
<barline location="right"><repeat direction="backward"/></barline>
</measure>
<measure number="3"><barline location="left"><repeat direction="forward"/></barline>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
</measure>
<measure number="4">
<note><pitch><step>F</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
<barline location="right"><repeat direction="backward"/></barline>
</measure>
</part></score-partwise>"#;
        let two = parse_musicxml(two_pairs).unwrap();
        assert_eq!(two.repeat_range, Some((0.0, 8.0)), "first pair drives the cycle range");
        assert_eq!(
            two.repeat_ranges,
            vec![(0.0, 8.0), (8.0, 16.0)],
            "all complete pairs collected in order"
        );

        // Batch 590: writing several ranges emits one barline
        // pair per range and parses back to the same list.
        let multi = export_musicxml_with_repeat(
            &parts,
            &[],
            &[],
            "Multi",
            &[],
            &KeySignatureContract::default(),
            &[],
            &[(0.0, 8.0), (8.0, 16.0)],
        )
        .unwrap();
        assert_eq!(
            parse_musicxml(&multi).unwrap().repeat_ranges,
            vec![(0.0, 8.0), (8.0, 16.0)],
            "multi-range export round-trips"
        );
    }

    #[test]
    fn transpose_shifts_written_pitches_to_sounding() {
        // Batch 599: <transpose><chromatic> shifts following
        // pitched notes (per part, changeable mid-part);
        // unpitched display pitches are not shifted.
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Clarinet</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time><transpose><diatonic>-1</diatonic><chromatic>-2</chromatic></transpose></attributes>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
<unpitched><display-step>B</display-step><display-octave>4</display-octave></unpitched>
<note><unpitched><display-step>B</display-step><display-octave>4</display-octave></unpitched><duration>4</duration><voice>1</voice></note>
</measure>
<measure number="2"><attributes><transpose><chromatic>3</chromatic></transpose></attributes>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let pitches: Vec<u8> = score.parts[0].notes.iter().map(|note| note.pitch).collect();
        assert_eq!(pitches.len(), 3, "notes: {:?}", score.parts[0].notes);
        assert_eq!(pitches[0], 60, "written D4 sounds C4 under chromatic -2");
        assert_eq!(pitches[2], 65, "written D4 sounds F4 after the +3 change");
        assert_ne!(pitches[1], 60, "unpitched display pitch is not transposed");
    }

    #[test]
    fn hairpin_wedges_round_trip_and_plain_notes_emit_none() {
        // Batch 500: crescendo/decrescendo span roles export as
        // <wedge> directions and parse back onto the same notes;
        // role-free parts emit no wedge at all.
        let mut parts = export_part();
        parts[0].notes[0].hairpin = 1;
        parts[0].notes[2].hairpin = 2;
        parts.push(MusicXmlExportPart {
            name: "Bass".to_owned(),
            notes: vec![
                MusicXmlExportNote {
                    start_beat: 0.0,
                    length_beats: 1.0,
                    pitch: 48,
                    velocity: 84,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 3,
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
                    stem_up: None,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                },
                MusicXmlExportNote {
                    start_beat: 1.0,
                    length_beats: 1.0,
                    pitch: 50,
                    velocity: 84,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 4,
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
                    stem_up: None,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                },
            ],
        });
        let xml = export_musicxml(&parts, &[], &[], "Wedges", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(xml.contains("<wedge type=\"crescendo\"/>"), "{xml}");
        assert!(xml.contains("<wedge type=\"decrescendo\"/>"), "{xml}");
        assert_eq!(xml.matches("<wedge type=\"stop\"/>").count(), 2, "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let roles = |part: usize| {
            score.parts[part]
                .notes
                .iter()
                .map(|note| note.hairpin)
                .collect::<Vec<_>>()
        };
        assert_eq!(roles(0), vec![1, 0, 2]);
        assert_eq!(roles(1), vec![3, 4]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("wedge"), "hairpin-free export:\n{plain}");
    }

    #[test]
    fn wedge_import_maps_spans_and_stop_wins_shared_boundary() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<direction><direction-type><wedge type="stop"/></direction-type></direction>
<direction><direction-type><wedge type="crescendo"/></direction-type></direction>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<direction><direction-type><wedge type="stop"/></direction-type></direction>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>F</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<direction><direction-type><wedge type="decrescendo"/></direction-type></direction>
<direction><direction-type><wedge type="stop"/></direction-type></direction>
<note><pitch><step>G</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>A</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let roles: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.hairpin)
            .collect();
        // Unmatched leading stop ignored; crescendo 1->2 over
        // C..E; decrescendo start + stop both land on G, and the
        // stop wins the shared boundary (one role per note).
        assert_eq!(roles, vec![1, 0, 2, 0, 4, 0]);
    }

    #[test]
    fn notation_marks_round_trip_and_plain_notes_emit_none() {
        // Batch 501: fermata / breath-mark / slur notations ride
        // one <notations> element and parse back onto the notes.
        let mut parts = export_part();
        parts[0].notes[0].fermata = true;
        parts[0].notes[1].breath = true;
        parts[0].notes[2].slur_start = true;
        parts[0].notes[2].slur_end = true;
        let xml = export_musicxml(&parts, &[], &[], "Marks", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(xml.contains("<fermata/>"), "{xml}");
        assert!(xml.contains("<breath-mark/>"), "{xml}");
        assert!(xml.contains("<slur type=\"stop\"/>"), "{xml}");
        assert!(xml.contains("<slur type=\"start\"/>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let flags: Vec<(bool, bool, bool, bool)> = score.parts[0]
            .notes
            .iter()
            .map(|note| (note.fermata, note.breath, note.slur_start, note.slur_end))
            .collect();
        assert_eq!(
            flags,
            vec![
                (true, false, false, false),
                (false, true, false, false),
                (false, false, true, true),
            ]
        );

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(
            !plain.contains("fermata") && !plain.contains("breath-mark") && !plain.contains("<slur"),
            "mark-free export:\n{plain}"
        );
    }

    #[test]
    fn notations_import_maps_marks_and_ignores_placement_types() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><fermata type="inverted"/></notations></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><slur type="start"/><articulations><breath-mark/></articulations></notations></note>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><slur type="stop"/></notations></note>
<note><pitch><step>F</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let flags: Vec<(bool, bool, bool, bool)> = score.parts[0]
            .notes
            .iter()
            .map(|note| (note.fermata, note.breath, note.slur_start, note.slur_end))
            .collect();
        assert_eq!(
            flags,
            vec![
                (true, false, false, false),
                (false, true, true, false),
                (false, false, false, true),
                (false, false, false, false),
            ]
        );
    }

    #[test]
    fn ottava_octave_changes_round_trip_and_plain_notes_emit_none() {
        // Batch 503: ottava roles export as <octave-change>
        // directions and parse back onto the same notes.
        let mut parts = export_part();
        parts[0].notes[0].ottava = 5;
        parts[0].notes[2].ottava = 6;
        parts.push(MusicXmlExportPart {
            name: "Bass".to_owned(),
            notes: vec![
                MusicXmlExportNote {
                    start_beat: 0.0,
                    length_beats: 1.0,
                    pitch: 48,
                    velocity: 84,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                    ottava: 7,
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
                    stem_up: None,
                },
                MusicXmlExportNote {
                    start_beat: 1.0,
                    length_beats: 1.0,
                    pitch: 50,
                    velocity: 84,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                    ottava: 8,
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
                    stem_up: None,
                },
            ],
        });
        let xml = export_musicxml(&parts, &[], &[], "Ottava", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(xml.contains("<octave-change type=\"15ma\"/>"), "{xml}");
        assert!(xml.contains("<octave-change type=\"15mb\"/>"), "{xml}");
        assert_eq!(xml.matches("<octave-change type=\"stop\"/>").count(), 2, "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let roles = |part: usize| {
            score.parts[part]
                .notes
                .iter()
                .map(|note| note.ottava)
                .collect::<Vec<_>>()
        };
        assert_eq!(roles(0), vec![5, 0, 6]);
        assert_eq!(roles(1), vec![7, 8]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("octave-change"), "ottava-free export:\n{plain}");
    }

    #[test]
    fn octave_change_import_maps_spans_and_stop_wins_shared_boundary() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<direction><direction-type><octave-change type="stop"/></direction-type></direction>
<direction><direction-type><octave-change type="up"/></direction-type></direction>
<note><pitch><step>C</step><octave>5</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>D</step><octave>5</octave></pitch><duration>1</duration><voice>1</voice></note>
<direction><direction-type><octave-change type="stop"/></direction-type></direction>
<note><pitch><step>E</step><octave>5</octave></pitch><duration>1</duration><voice>1</voice></note>
<direction><direction-type><octave-change type="down"/></direction-type></direction>
<direction><direction-type><octave-change type="stop"/></direction-type></direction>
<note><pitch><step>F</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>G</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let roles: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.ottava)
            .collect();
        // Unmatched leading stop ignored; up span 1->2 over
        // C..E; down start + stop both land on F and the stop
        // wins the shared boundary (one role per note).
        assert_eq!(roles, vec![1, 0, 2, 4, 0]);
    }

    #[test]
    fn harmony_round_trip_and_plain_export_emits_none() {
        // Batch 505: chord symbols export as <harmony> on part 0
        // and parse back with root/kind-derived intervals+names.
        let chords = vec![
            MusicXmlChordEvent {
                beat: 0.0,
                root: 60,
                intervals: vec![0, 4, 7],
                name: "C".to_owned(),
            },
            MusicXmlChordEvent {
                beat: 2.0,
                root: 69,
                intervals: vec![0, 3, 7],
                name: "Am".to_owned(),
            },
            MusicXmlChordEvent {
                beat: 3.0,
                root: 67,
                intervals: vec![0, 4, 7, 10],
                name: "G7".to_owned(),
            },
            MusicXmlChordEvent {
                beat: 1.0,
                root: 60,
                intervals: vec![0, 4, 7, 11, 14],
                name: "Cmaj9".to_owned(),
            },
            MusicXmlChordEvent {
                beat: 3.5,
                root: 67,
                intervals: vec![0, 4, 7, 10, 14],
                name: "G9".to_owned(),
            },
        ];
        let xml = export_musicxml(
            &export_part(),
            &[],
            &[],
            "Chords",
            &[],
            &KeySignatureContract::default(),
            &chords,
        )
        .unwrap();
        assert!(xml.contains("<harmony><root><root-step>C</root-step></root><kind>major</kind>"), "{xml}");
        assert!(xml.contains("<root-step>A</root-step></root><kind>minor</kind>"), "{xml}");
        assert!(xml.contains("<root-step>G</root-step></root><kind>dominant</kind>"), "{xml}");
        // Extensions beyond the kind base ride as `add` degrees
        // even with a named kind (9th = degree 9, alter 0).
        assert!(xml.contains("<kind>major-seventh</kind><degree><degree-value>9</degree-value><degree-alter>0</degree-alter><degree-type>add</degree-type></degree><offset>480</offset>"), "{xml}");
        assert!(xml.contains("<kind>dominant</kind><degree><degree-value>9</degree-value><degree-alter>0</degree-alter><degree-type>add</degree-type></degree><offset>1680</offset>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let round_tripped: Vec<(f64, u8, Vec<u8>, &str)> = score
            .chord_events
            .iter()
            .map(|event| (event.beat, event.root, event.intervals.clone(), event.name.as_str()))
            .collect();
        assert_eq!(
            round_tripped,
            vec![
                (0.0, 0, vec![0, 4, 7], "C"),
                (1.0, 0, vec![0, 4, 7, 11, 14], "Cmaj7"),
                (2.0, 9, vec![0, 3, 7], "Am"),
                (3.0, 7, vec![0, 4, 7, 10], "G7"),
                (3.5, 7, vec![0, 4, 7, 10, 14], "G7"),
            ]
        );

        let plain = export_musicxml(
            &export_part(),
            &[],
            &[],
            "Plain",
            &[],
            &KeySignatureContract::default(),
            &[],
        )
        .unwrap();
        assert!(!plain.contains("<harmony>"), "chord-free export:\n{plain}");
    }

    #[test]
    fn harmony_import_reads_degrees_skips_rootless_and_honors_offset() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<harmony><function>ii</function><kind>minor</kind></harmony>
<harmony><root><root-step>F</root-step><root-alter>1</root-alter></root><kind>other</kind><degree><degree-value>7</degree-value><degree-alter>-1</degree-alter><degree-type>add</degree-type></degree></harmony>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<harmony><root><root-step>G</root-step></root><kind>dominant</kind><offset>1</offset></harmony>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>2</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let events: Vec<(f64, u8, Vec<u8>, &str)> = score
            .chord_events
            .iter()
            .map(|event| (event.beat, event.root, event.intervals.clone(), event.name.as_str()))
            .collect();
        // Rootless <function> harmony skipped; F# other + b7
        // degree at beat 0; G7 at cursor 1 + offset 1 = beat 2.
        assert_eq!(
            events,
            vec![
                (0.0, 6, vec![0, 10], "F#"),
                (2.0, 7, vec![0, 4, 7, 10], "G7"),
            ]
        );
        // Kind derivation pins (superset matching; extensions
        // beyond the kind base become `add` degrees).
        assert_eq!(
            musicxml_chord_kind(&[0, 4, 7, 10, 14]),
            ("dominant", vec![(9, 0)])
        );
        assert_eq!(
            musicxml_chord_kind(&[0, 4, 7, 11, 14]),
            ("major-seventh", vec![(9, 0)])
        );
        assert_eq!(musicxml_chord_kind(&[0, 3, 6, 10]).0, "half-diminished");
        assert_eq!(musicxml_chord_kind(&[0, 5, 7]).0, "suspended-fourth");
        assert_eq!(musicxml_chord_kind(&[0, 7]).0, "power");
        assert_eq!(
            musicxml_chord_kind(&[0, 1, 6]),
            ("other", vec![(2, -1), (5, -1)])
        );
    }

    #[test]
    fn ornaments_round_trip_and_plain_export_emits_none() {
        // Batch 512: ornament codes export as <ornaments>
        // notations and parse back onto the same notes.
        let mut parts = export_part();
        parts[0].notes[0].ornament = 1;
        parts[0].notes[1].ornament = 2;
        parts[0].notes[2].ornament = 3;
        parts.push(MusicXmlExportPart {
            name: "Bass".to_owned(),
            notes: vec![
                MusicXmlExportNote {
                    start_beat: 0.0,
                    length_beats: 1.0,
                    pitch: 48,
                    velocity: 84,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                    ottava: 0,
                    ornament: 4,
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
                    stem_up: None,
                },
                MusicXmlExportNote {
                    start_beat: 1.0,
                    length_beats: 1.0,
                    pitch: 50,
                    velocity: 84,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                    ottava: 0,
                    ornament: 5,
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
                    stem_up: None,
                },
                MusicXmlExportNote {
                    start_beat: 2.0,
                    length_beats: 1.0,
                    pitch: 52,
                    velocity: 84,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                    ottava: 0,
                    ornament: 6,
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
                    stem_up: None,
                },
                MusicXmlExportNote {
                    start_beat: 3.0,
                    length_beats: 1.0,
                    pitch: 53,
                    velocity: 84,
                    voice: 0,
                    lyric: String::new(),
                    grace: false,
                    hairpin: 0,
                    fermata: false,
                    volta: 0,
                    breath: false,
                    slur_start: false,
                    slur_end: false,
                    ottava: 0,
                    ornament: 7,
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
                    stem_up: None,
                },
            ],
        });
        let xml = export_musicxml(&parts, &[], &[], "Ornaments", &[], &KeySignatureContract::default(), &[]).unwrap();
        for needle in [
            "<ornaments><trill-mark/></ornaments>",
            "<ornaments><turn/></ornaments>",
            "<ornaments><inverted-turn/></ornaments>",
            "<ornaments><mordent/></ornaments>",
            "<ornaments><inverted-mordent/></ornaments>",
            "<ornaments><shake/></ornaments>",
            "<ornaments><schleifer/></ornaments>",
        ] {
            assert!(xml.contains(needle), "{needle} missing:\n{xml}");
        }
        let score = parse_musicxml(&xml).unwrap();
        let ornaments = |part: usize| {
            score.parts[part]
                .notes
                .iter()
                .map(|note| note.ornament)
                .collect::<Vec<_>>()
        };
        assert_eq!(ornaments(0), vec![1, 2, 3]);
        assert_eq!(ornaments(1), vec![4, 5, 6, 7]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("ornaments"), "ornament-free export:\n{plain}");
    }

    #[test]
    fn ornaments_import_maps_elements_and_unknown_reads_none() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><ornaments><trill-mark/></ornaments></notations></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><ornaments><turn/></ornaments></notations></note>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><ornaments><shake/></ornaments></notations></note>
<note><pitch><step>F</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><ornaments><schleifer/></ornaments></notations></note>
<note><pitch><step>G</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><ornaments><wavy-line/></ornaments></notations></note>
<note><pitch><step>A</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let ornaments: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.ornament)
            .collect();
        assert_eq!(ornaments, vec![1, 2, 6, 7, 0, 0]);
    }

    #[test]
    fn arpeggio_round_trip_and_plain_export_emits_none() {
        // Batch 514: the arpeggio flag exports as <arpeggiate/>
        // inside notations and parses back onto the note.
        let mut parts = export_part();
        parts[0].notes[1].arpeggio = true;
        let xml = export_musicxml(&parts, &[], &[], "Arp", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(xml.contains("<arpeggiate/>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let flags: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.arpeggio)
            .collect();
        assert_eq!(flags, vec![false, true, false]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("arpeggiate"), "arpeggio-free export:\n{plain}");
    }

    #[test]
    fn arpeggiate_import_maps_onto_note() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><arpeggiate type="up"/></notations></note>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let flags: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.arpeggio)
            .collect();
        assert_eq!(flags, vec![true, false]);
    }

    #[test]
    fn tremolo_round_trip_and_plain_export_emits_none() {
        // Batch 516: slash counts export as <tremolo> notations
        // and parse back onto the same notes.
        let mut parts = export_part();
        parts[0].notes[0].tremolo = 1;
        parts[0].notes[1].tremolo = 3;
        let xml = export_musicxml(&parts, &[], &[], "Trem", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(xml.contains("<tremolo type=\"single\">1</tremolo>"), "{xml}");
        assert!(xml.contains("<tremolo type=\"single\">3</tremolo>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let counts: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.tremolo)
            .collect();
        assert_eq!(counts, vec![1, 3, 0]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("tremolo"), "tremolo-free export:\n{plain}");
    }

    #[test]
    fn tremolo_import_maps_types_and_ignores_start_stop() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><tremolo type="single">2</tremolo></notations></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><tremolo type="double"/></notations></note>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><tremolo type="start">3</tremolo></notations></note>
<note><pitch><step>F</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let counts: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.tremolo)
            .collect();
        assert_eq!(counts, vec![2, 2, 0, 0]);
    }

    #[test]
    fn glissando_round_trip_and_plain_export_emits_none() {
        // Batch 517: glissando span roles export as <glissando>
        // notations and parse back onto the same notes.
        let mut parts = export_part();
        parts[0].notes[0].gliss_start = true;
        parts[0].notes[2].gliss_end = true;
        let xml = export_musicxml(&parts, &[], &[], "Gliss", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(xml.contains("<glissando type=\"start\"/>"), "{xml}");
        assert!(xml.contains("<glissando type=\"stop\"/>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let flags: Vec<(bool, bool)> = score.parts[0]
            .notes
            .iter()
            .map(|note| (note.gliss_start, note.gliss_end))
            .collect();
        assert_eq!(flags, vec![(true, false), (false, false), (false, true)]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("glissando"), "glissando-free export:\n{plain}");
    }

    #[test]
    fn glissando_import_maps_start_and_stop() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><glissando type="start"/></notations></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><glissando type="stop"/></notations></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let flags: Vec<(bool, bool)> = score.parts[0]
            .notes
            .iter()
            .map(|note| (note.gliss_start, note.gliss_end))
            .collect();
        assert_eq!(flags, vec![(true, false), (false, false), (false, true)]);
    }

    #[test]
    fn cue_round_trip_and_plain_export_emits_none() {
        // Batch 518: cue notes export <cue/> and parse back.
        let mut parts = export_part();
        parts[0].notes[1].cue = true;
        let xml = export_musicxml(&parts, &[], &[], "Cue", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert_eq!(xml.matches("<cue/>").count(), 1, "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let flags: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.cue)
            .collect();
        assert_eq!(flags, vec![false, true, false]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("<cue"), "cue-free export:\n{plain}");
    }

    #[test]
    fn cue_import_maps_note_element() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><cue/><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let flags: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.cue)
            .collect();
        assert_eq!(flags, vec![true, false]);
    }

    #[test]
    fn harmonic_round_trip_and_plain_export_emits_none() {
        // Batch 519: harmonic notes export <notehead>diamond
        // and parse back; other noteheads read as normal.
        let mut parts = export_part();
        parts[0].notes[1].harmonic = true;
        let xml = export_musicxml(&parts, &[], &[], "Harm", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert_eq!(xml.matches("<notehead>diamond</notehead>").count(), 1, "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let flags: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.harmonic)
            .collect();
        assert_eq!(flags, vec![false, true, false]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("notehead"), "harmonic-free export:\n{plain}");
    }

    #[test]
    fn harmonic_import_maps_diamond_notehead_only() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><notehead>diamond</notehead></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><notehead>slash</notehead></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let flags: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.harmonic)
            .collect();
        assert_eq!(flags, vec![true, false]);
    }

    #[test]
    fn fingering_round_trip_and_plain_export_emits_none() {
        // Batch 522: fingering digits export inside
        // articulations and parse back onto the same notes.
        let mut parts = export_part();
        parts[0].notes[0].fingering = 3;
        parts[0].notes[0].breath = true;
        parts[0].notes[2].fingering = 5;
        let xml = export_musicxml(&parts, &[], &[], "Finger", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(
            xml.contains("<articulations><breath-mark/><fingering>3</fingering></articulations>"),
            "{xml}"
        );
        assert!(xml.contains("<fingering>5</fingering>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let digits: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.fingering)
            .collect();
        assert_eq!(digits, vec![3, 0, 5]);
        assert!(score.parts[0].notes[0].breath);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("fingering"), "fingering-free export:\n{plain}");
    }

    #[test]
    fn fingering_import_maps_first_digit_and_clamps() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><articulations><fingering>4</fingering><fingering>2</fingering></articulations></notations></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><articulations><fingering>9</fingering></articulations></notations></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let digits: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.fingering)
            .collect();
        assert_eq!(digits, vec![4, 5]);
    }

    #[test]
    fn let_ring_round_trip_and_plain_export_emits_none() {
        // Batch 526: let-ring marks export as <laissez-vibrer/>
        // notations and parse back onto the same notes.
        let mut parts = export_part();
        parts[0].notes[1].let_ring = true;
        let xml = export_musicxml(&parts, &[], &[], "LetRing", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert_eq!(xml.matches("<laissez-vibrer/>").count(), 1, "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let flags: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.let_ring)
            .collect();
        assert_eq!(flags, vec![false, true, false]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("laissez"), "let-ring-free export:\n{plain}");
    }

    #[test]
    fn let_ring_import_maps_notation_element() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><laissez-vibrer/></notations></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let flags: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.let_ring)
            .collect();
        assert_eq!(flags, vec![true, false]);
    }

    #[test]
    fn slash_head_round_trip_and_plain_export_emits_none() {
        // Batch 531: slash heads export <notehead>slash and
        // parse back; harmonic diamond wins when both set.
        let mut parts = export_part();
        parts[0].notes[0].slash_head = true;
        parts[0].notes[1].slash_head = true;
        parts[0].notes[1].harmonic = true;
        let xml = export_musicxml(&parts, &[], &[], "Slash", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert_eq!(xml.matches("<notehead>slash</notehead>").count(), 1, "{xml}");
        assert_eq!(xml.matches("<notehead>diamond</notehead>").count(), 1, "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let slash: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.slash_head)
            .collect();
        let harmonic: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.harmonic)
            .collect();
        assert_eq!(slash, vec![true, false, false]);
        assert_eq!(harmonic, vec![false, true, false]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("notehead"), "notehead-free export:\n{plain}");
    }

    #[test]
    fn slash_head_import_maps_notehead_value() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><notehead>slash</notehead></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><notehead>diamond</notehead></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let slash: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.slash_head)
            .collect();
        let harmonic: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.harmonic)
            .collect();
        assert_eq!(slash, vec![true, false]);
        assert_eq!(harmonic, vec![false, true]);
    }

    #[test]
    fn string_number_round_trip_and_plain_export_emits_none() {
        // Batch 532: string numbers export as technical
        // <string> notations and parse back onto the notes.
        let mut parts = export_part();
        parts[0].notes[0].string_number = 4;
        parts[0].notes[2].string_number = 6;
        let xml = export_musicxml(&parts, &[], &[], "Strings", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(xml.contains("<technical><string>4</string></technical>"), "{xml}");
        assert!(xml.contains("<technical><string>6</string></technical>"), "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let digits: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.string_number)
            .collect();
        assert_eq!(digits, vec![4, 0, 6]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("<technical>"), "string-free export:\n{plain}");
    }

    #[test]
    fn string_number_import_maps_first_and_clamps() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><technical><string>3</string><string>5</string></technical></notations></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><notations><technical><string>9</string></technical></notations></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let digits: Vec<u8> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.string_number)
            .collect();
        assert_eq!(digits, vec![3, 6]);
    }

    #[test]
    fn parenthesized_round_trip_and_plain_export_emits_none() {
        // Parenthesized heads export as <notehead
        // parentheses="yes"> (over the normal/diamond head
        // text) and parse back; plain notes emit nothing.
        let mut parts = export_part();
        parts[0].notes[0].parenthesized = true;
        parts[0].notes[1].parenthesized = true;
        parts[0].notes[1].harmonic = true;
        parts[0].notes[2].slash_head = true;
        let xml = export_musicxml(&parts, &[], &[], "Paren", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert_eq!(xml.matches("<notehead parentheses=\"yes\">normal</notehead>").count(), 1, "{xml}");
        assert_eq!(xml.matches("<notehead parentheses=\"yes\">diamond</notehead>").count(), 1, "{xml}");
        assert_eq!(xml.matches("<notehead>slash</notehead>").count(), 1, "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let paren: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.parenthesized)
            .collect();
        let harmonic: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.harmonic)
            .collect();
        let slash: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.slash_head)
            .collect();
        assert_eq!(paren, vec![true, true, false]);
        assert_eq!(harmonic, vec![false, true, false]);
        assert_eq!(slash, vec![false, false, true]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("parentheses"), "paren-free export:\n{plain}");
    }

    #[test]
    fn parenthesized_import_maps_notehead_attribute() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><notehead parentheses="yes">normal</notehead></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><notehead parentheses="yes">slash</notehead></note>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><notehead parentheses="no">diamond</notehead></note>
<note><pitch><step>F</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let paren: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.parenthesized)
            .collect();
        let slash: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.slash_head)
            .collect();
        let harmonic: Vec<bool> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.harmonic)
            .collect();
        assert_eq!(paren, vec![true, true, false, false]);
        assert_eq!(slash, vec![false, true, false, false]);
        assert_eq!(harmonic, vec![false, false, true, false]);
    }

    #[test]
    fn stem_up_round_trip_and_plain_export_emits_none() {
        // Stem overrides export as <stem>up|down</stem>
        // (after the notehead, before notations) and parse
        // back; auto (None) notes emit nothing.
        let mut parts = export_part();
        parts[0].notes[0].stem_up = Some(true);
        parts[0].notes[1].stem_up = Some(false);
        let xml = export_musicxml(&parts, &[], &[], "Stem", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert_eq!(xml.matches("<stem>up</stem>").count(), 1, "{xml}");
        assert_eq!(xml.matches("<stem>down</stem>").count(), 1, "{xml}");
        let score = parse_musicxml(&xml).unwrap();
        let stems: Vec<Option<bool>> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.stem_up)
            .collect();
        assert_eq!(stems, vec![Some(true), Some(false), None]);

        let plain = export_musicxml(&export_part(), &[], &[], "Plain", &[], &KeySignatureContract::default(), &[]).unwrap();
        assert!(!plain.contains("<stem>"), "stem-free export:\n{plain}");
    }

    #[test]
    fn stem_up_import_maps_stem_element() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><stem>up</stem></note>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><stem>down</stem><type>quarter</type></note>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type><stem>none</stem></note>
<note><pitch><step>F</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type></note>
</measure>
</part></score-partwise>"#;
        let score = parse_musicxml(xml).unwrap();
        let stems: Vec<Option<bool>> = score.parts[0]
            .notes
            .iter()
            .map(|note| note.stem_up)
            .collect();
        assert_eq!(stems, vec![Some(true), Some(false), None, None]);
    }

    #[test]
    fn malformed_containers_and_text_are_rejected() {
        assert!(parse_musicxml_bytes(b"PK\x03\x04garbage").is_err());
        assert!(parse_musicxml_bytes(&[0xff, 0xfe, 0x00, 0x01]).is_err());
        assert!(parse_musicxml_bytes(b"").is_err());
    }
}
