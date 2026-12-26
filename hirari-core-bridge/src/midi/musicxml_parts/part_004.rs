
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
