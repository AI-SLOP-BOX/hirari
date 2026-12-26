

impl TempoEventContract {
    pub fn validate(&self) -> Result<()> {
        if !self.beat.is_finite()
            || self.beat < 0.0
            || !self.bpm.is_finite()
            || !(20.0..=300.0).contains(&self.bpm)
        {
            bail!("invalid tempo event");
        }
        Ok(())
    }
}

/// A single accidental as painted on the notation staff. Display-only:
/// stored pitches stay chromatic MIDI numbers; this is the spelling the
/// pitch receives under a key signature.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum NotationAccidental {
    Sharp,
    Flat,
    Natural,
}

impl NotationAccidental {
    /// ASCII glyph following the notation file's text idiom: `#` for a
    /// sharp, `b` for a flat, and the natural sign for a cancellation.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Sharp => "#",
            Self::Flat => "b",
            Self::Natural => "\u{266e}",
        }
    }
}

/// Spelling of one chromatic pitch under a key signature: the staff
/// letter it sits on, that letter's alteration from its natural pitch
/// (`-1`, `0`, or `1` — never a double, for fifths in `-7..=7`), the
/// accidental glyph to paint (`None` when the pitch is diatonic to the
/// signature), and the diatonic staff step on the same scale
/// `draw_notation` uses (C4 == 0, seven steps per octave), so a flat
/// spelled pitch paints on its own letter's row, not the row below.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PitchSpelling {
    pub letter: char,
    /// Index into C D E F G A B (0 == C).
    pub letter_index: u8,
    pub alter: i8,
    pub accidental: Option<NotationAccidental>,
    pub diatonic_step: i32,
}

/// Major/minor family of a key signature. For a modal project scale the
/// signature is still named by its relative major/minor pair, so this
/// is the signature's family, not necessarily the tonal scale's mode.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum KeySignatureMode {
    Major,
    Minor,
}

impl KeySignatureMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Major => "major",
            Self::Minor => "minor",
        }
    }

    pub fn is_minor(self) -> bool {
        matches!(self, Self::Minor)
    }
}

/// The project key signature: a count of fifths plus a major/minor
/// family. Positive `fifths` is that many sharps, negative that many
/// flats (`-7..=7` covers every standard signature, Cb major through
/// C# major and their natural minors).
///
/// This is a *derived* value, not a second stored key: the project
/// document already persists the single source of truth
/// (`metadata.key_root` + `metadata.scale_type`, validated in
/// `project_validation.rs` and overlaid/restored with the tonal state),
/// so the signature is computed from it by
/// [`KeySignatureContract::from_tonal_scale`] and legacy documents stay
/// byte-identical. Because the stored root is a pitch class, enharmonic
/// signature spellings that share that class collapse to the canonical
/// one the existing KEY root names use (C#, Eb, F#, Ab, Bb): setting Db
/// major (`-5`) reads back as C# major (`7`). The pure fifths table
/// itself covers all fifteen signatures without loss.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct KeySignatureContract {
    pub fifths: i8,
    pub mode: KeySignatureMode,
}

impl Default for KeySignatureContract {
    fn default() -> Self {
        Self::from_fifths(0, KeySignatureMode::Major)
            .expect("zero fifths is a valid signature")
    }
}

/// Staff letters in diatonic order; index 0 is C.
const KEY_LETTERS: [char; 7] = ['C', 'D', 'E', 'F', 'G', 'A', 'B'];
/// Natural pitch class of each staff letter, same order as [`KEY_LETTERS`].
const KEY_NATURAL_PCS: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];
/// Sharps in signature order (F#, C#, G#, D#, A#, E#, B#) as letter
/// indices, and flats in signature order (Bb, Eb, Ab, Db, Gb, Cb, Fb).
const KEY_SHARP_ORDER: [usize; 7] = [3, 0, 4, 1, 5, 2, 6];
const KEY_FLAT_ORDER: [usize; 7] = [6, 2, 5, 1, 4, 0, 3];
/// Canonical spelling of each root pitch class, matching the KEY root
/// cycler names (`C, C#, D, Eb, E, F, F#, G, Ab, A, Bb, B`) so a derived
/// signature never disagrees with the transport KEY readout.
const KEY_ROOT_SPELLINGS: [(char, i8); 12] = [
    ('C', 0),
    ('C', 1),
    ('D', 0),
    ('E', -1),
    ('E', 0),
    ('F', 0),
    ('F', 1),
    ('G', 0),
    ('A', -1),
    ('A', 0),
    ('B', -1),
    ('B', 0),
];

fn key_alter_diff(pc: i32, natural_pc: i32) -> i8 {
    match (pc - natural_pc).rem_euclid(12) {
        0 => 0,
        1 => 1,
        11 => -1,
        // Unreachable for the fifths/tonic combinations this module
        // constructs (every one lands within a semitone of a natural
        // letter); the tests assert the full table.
        _ => 0,
    }
}

fn key_tonic_spelling(fifths: i8, mode: KeySignatureMode) -> (char, i8) {
    let fifths = i32::from(fifths);
    let major_letter = (4 * fifths).rem_euclid(7) as usize;
    let major_pc = (7 * fifths).rem_euclid(12);
    match mode {
        KeySignatureMode::Major => (
            KEY_LETTERS[major_letter],
            key_alter_diff(major_pc, KEY_NATURAL_PCS[major_letter]),
        ),
        KeySignatureMode::Minor => {
            let minor_letter = (major_letter + 5) % 7;
            let minor_pc = (major_pc + 9).rem_euclid(12);
            (
                KEY_LETTERS[minor_letter],
                key_alter_diff(minor_pc, KEY_NATURAL_PCS[minor_letter]),
            )
        }
    }
}

impl KeySignatureContract {
    pub fn from_fifths(fifths: i8, mode: KeySignatureMode) -> Option<Self> {
        (-7..=7).contains(&fifths).then_some(Self { fifths, mode })
    }

    pub fn validate(&self) -> Result<()> {
        if !(-7..=7).contains(&self.fifths) {
            bail!("invalid key signature");
        }
        Ok(())
    }

    pub fn sharp_count(&self) -> u8 {
        self.fifths.max(0) as u8
    }

    pub fn flat_count(&self) -> u8 {
        (-i32::from(self.fifths)).max(0) as u8
    }

    /// Pitch class of the signature's tonic: the major tonic of the
    /// fifths count, or its relative minor tonic for a minor signature.
    pub fn tonic_pitch_class(&self) -> u8 {
        let major = (7 * i32::from(self.fifths)).rem_euclid(12);
        let tonic = match self.mode {
            KeySignatureMode::Major => major,
            KeySignatureMode::Minor => (major + 9).rem_euclid(12),
        };
        tonic as u8
    }

    /// `(letter, alter)` of the signature tonic, e.g. `('E', -1)` for
    /// Eb major / C minor's relative major is `('E', -1)` too — the
    /// mode selects which tonic of the pair is returned.
    pub fn tonic_spelling(&self) -> (char, i8) {
        key_tonic_spelling(self.fifths, self.mode)
    }

    /// Display name such as `"Eb major"` or `"C# minor"`.
    pub fn tonic_name(&self) -> String {
        let (letter, alter) = self.tonic_spelling();
        let suffix = match alter {
            -1 => "b",
            1 => "#",
            _ => "",
        };
        format!("{letter}{suffix} {}", self.mode.as_str())
    }

    /// The signature's altered letters in signature order, as
    /// `(letter, alter)` pairs — sharps first-to-last for positive
    /// fifths, flats for negative, empty for C major / A minor.
    pub fn signature_alterations(&self) -> Vec<(char, i8)> {
        if self.fifths > 0 {
            KEY_SHARP_ORDER[..self.fifths as usize]
                .iter()
                .map(|&index| (KEY_LETTERS[index], 1))
                .collect()
        } else if self.fifths < 0 {
            KEY_FLAT_ORDER[..(-i32::from(self.fifths)) as usize]
                .iter()
                .map(|&index| (KEY_LETTERS[index], -1))
                .collect()
        } else {
            Vec::new()
        }
    }

    fn key_alteration_index(&self, letter_index: usize) -> i8 {
        if self.fifths > 0 && KEY_SHARP_ORDER[..self.fifths as usize].contains(&letter_index) {
            1
        } else if self.fifths < 0
            && KEY_FLAT_ORDER[..(-i32::from(self.fifths)) as usize].contains(&letter_index)
        {
            -1
        } else {
            0
        }
    }

    /// This signature's alteration for a staff letter (`'C'`..='B'`);
    /// unknown letters are unaltered.
    pub fn key_alteration(&self, letter: char) -> i8 {
        KEY_LETTERS
            .iter()
            .position(|&candidate| candidate == letter)
            .map_or(0, |index| self.key_alteration_index(index))
    }

    fn from_tonic_spelling(tonic: (char, i8), mode: KeySignatureMode) -> Option<Self> {
        (-7..=7).find_map(|fifths| {
            (key_tonic_spelling(fifths, mode) == tonic)
                .then_some(Self { fifths, mode })
        })
    }

    /// Signature for a tonic pitch class under the canonical root
    /// spellings (see [`KEY_ROOT_SPELLINGS`]).
    pub fn from_tonic_pitch_class(tonic_pc: u8, mode: KeySignatureMode) -> Option<Self> {
        let tonic = *KEY_ROOT_SPELLINGS.get(usize::from(tonic_pc))?;
        Self::from_tonic_spelling(tonic, mode)
    }

    /// Derives the signature from the persisted tonal state
    /// (`key_root` pitch class + `set_tonal_scale` scale index
    /// `0..=10`, plus the declared-but-unreachable 11). Modal scales
    /// project onto the signature of their relative major/minor pair:
    /// Dorian on the major a step below, Lydian a fourth below,
    /// Mixolydian a fifth below, Phrygian/Locrian likewise, and the
    /// harmonic/melodic minor signatures are the natural-minor ones
    /// (their raised degrees paint as accidentals).
    pub fn from_tonal_scale(root_pc: i32, scale_type: u32) -> Option<Self> {
        // (letter steps down to the relative-major tonic, semitones to
        // add to the root to reach it, signature family)
        let (letter_offset, semitone_delta, mode) = match scale_type {
            0 | 10 => (0usize, 0i32, KeySignatureMode::Major),
            1 | 2 | 3 | 8 | 11 => (5, 3, KeySignatureMode::Minor),
            4 => (1, 10, KeySignatureMode::Minor),
            5 => (2, 8, KeySignatureMode::Minor),
            6 => (3, 7, KeySignatureMode::Major),
            7 => (4, 5, KeySignatureMode::Major),
            9 => (6, 1, KeySignatureMode::Minor),
            _ => return None,
        };
        let root_pc = root_pc.rem_euclid(12);
        let (root_letter, _) = KEY_ROOT_SPELLINGS[root_pc as usize];
        let root_letter_index = KEY_LETTERS
            .iter()
            .position(|&letter| letter == root_letter)?;
        let relative_letter =
            KEY_LETTERS[(root_letter_index + 7 - letter_offset) % 7];
        let relative_index = KEY_LETTERS
            .iter()
            .position(|&letter| letter == relative_letter)?;
        let relative_pc = (root_pc + semitone_delta).rem_euclid(12);
        let relative_alter =
            key_alter_diff(relative_pc, KEY_NATURAL_PCS[relative_index]);
        Self::from_tonic_spelling((relative_letter, relative_alter), KeySignatureMode::Major)
            .map(|signature| Self {
                mode,
                ..signature
            })
    }

    /// The major/minor tonal state this signature sets: tonic pitch
    /// class plus the `set_tonal_scale` index (0 major, 1 minor).
    pub fn to_tonal_scale(&self) -> (u8, u32) {
        (
            self.tonic_pitch_class(),
            match self.mode {
                KeySignatureMode::Major => 0,
                KeySignatureMode::Minor => 1,
            },
        )
    }

    fn spelling_for(&self, pitch: u8, letter_index: usize, alter: i8, accidental: Option<NotationAccidental>) -> PitchSpelling {
        let natural_midi = i32::from(pitch) - i32::from(alter);
        PitchSpelling {
            letter: KEY_LETTERS[letter_index],
            letter_index: letter_index as u8,
            alter,
            accidental,
            diatonic_step: (natural_midi.div_euclid(12) - 5) * 7 + letter_index as i32,
        }
    }

    /// Correct notation spelling of `pitch` under this signature.
    /// Diatonic pitches take their signature letter with no accidental;
    /// a pitch on a natural letter outside the signature takes a
    /// natural sign; any other black-key pitch takes a sharp on the
    /// letter below in sharp keys (fifths >= 0) or a flat on the letter
    /// above in flat keys. Display-only: callers keep the chromatic
    /// pitch and paint this spelling's step and accidental.
    pub fn spelling(&self, pitch: u8) -> PitchSpelling {
        let pc = i32::from(pitch % 12);
        for letter_index in 0..7 {
            let alter = self.key_alteration_index(letter_index);
            if (KEY_NATURAL_PCS[letter_index] + i32::from(alter)).rem_euclid(12) == pc {
                return self.spelling_for(pitch, letter_index, alter, None);
            }
        }
        if let Some(letter_index) = KEY_NATURAL_PCS.iter().position(|&natural| natural == pc) {
            return self.spelling_for(pitch, letter_index, 0, Some(NotationAccidental::Natural));
        }
        if self.fifths >= 0 {
            let letter_index = KEY_NATURAL_PCS
                .iter()
                .position(|&natural| natural == pc - 1)
                .expect("every black pitch class sits above a natural letter");
            self.spelling_for(pitch, letter_index, 1, Some(NotationAccidental::Sharp))
        } else {
            let letter_index = KEY_NATURAL_PCS
                .iter()
                .position(|&natural| natural == pc + 1)
                .expect("every black pitch class sits below a natural letter");
            self.spelling_for(pitch, letter_index, -1, Some(NotationAccidental::Flat))
        }
    }
}

impl AutomationPointContract {
    pub fn validate(&self) -> Result<()> {
        if !self.time.is_finite()
            || self.time < 0.0
            || self.time.fract() != 0.0
            || !self.value.is_finite()
            || !self.curve.is_valid()
        {
            bail!("invalid automation point");
        }
        Ok(())
    }
}

/// One key-signature change on the project timeline (batch 477):
/// from `beat` onward the signature is `fifths`/`minor` until the
/// next event. Events are stored in strictly increasing beat
/// order (document validation enforces the canonical order, like
/// markers). The single derived project signature
/// ([`KeySignatureContract`] via the tonal state) remains the
/// fallback before the first event and drives tonal consumers;
/// notation spelling and MusicXML interchange resolve per-onset
/// through [`key_signature_at`].
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct KeySignatureEventContract {
    pub beat: f64,
    pub fifths: i8,
    #[serde(default)]
    pub minor: bool,
}

/// One authored repeat section (batch 572): a repeat range
/// stored as project data, independent of the single transport
/// cycle. Sections are kept in canonical `(start_beat,
/// end_beat, id)` order and may not overlap (touching is fine).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepeatSectionContract {
    pub id: u32,
    pub start_beat: f64,
    pub end_beat: f64,
}

/// One custom drum-lane name override (batch 602): the lane
/// label shown for `pitch` in drum mode, replacing the
/// built-in GM table entry. Canonical order is pitch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrumLaneNameContract {
    pub pitch: u8,
    pub name: String,
}

impl DrumLaneNameContract {
    pub fn validate(&self) -> Result<()> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > 64 {
            bail!("drum lane name must be 1..=64 characters");
        }
        if name.chars().any(|c| c.is_control()) {
            bail!("drum lane name must not contain control characters");
        }
        Ok(())
    }
}

impl RepeatSectionContract {
    pub fn validate(&self) -> Result<()> {
        if self.id == 0 {
            bail!("repeat section id must be nonzero");
        }
        if !self.start_beat.is_finite() || self.start_beat < 0.0 {
            bail!("repeat section start beat must be finite and non-negative");
        }
        if !self.end_beat.is_finite() || self.end_beat <= self.start_beat {
            bail!("repeat section end beat must be finite and after the start");
        }
        Ok(())
    }
}

impl KeySignatureEventContract {
    pub fn validate(&self) -> Result<()> {
        if !self.beat.is_finite() || self.beat < 0.0 {
            bail!("key signature event beat must be finite and non-negative");
        }
        if !(-7..=7).contains(&self.fifths) {
            bail!("key signature event fifths is outside -7..=7");
        }
        Ok(())
    }

    pub fn signature(&self) -> KeySignatureContract {
        KeySignatureContract::from_fifths(
            self.fifths,
            if self.minor {
                KeySignatureMode::Minor
            } else {
                KeySignatureMode::Major
            },
        )
        .unwrap_or_default()
    }
}

/// Signature active at `beat`: the last event at-or-before it, or
/// `fallback` (the derived project signature) before the first
/// event. `events` must be in the canonical strictly-increasing
/// beat order (document validation guarantees it); a non-finite
/// beat resolves to the fallback.
pub fn key_signature_at(
    events: &[KeySignatureEventContract],
    beat: f64,
    fallback: KeySignatureContract,
) -> KeySignatureContract {
    if !beat.is_finite() {
        return fallback;
    }
    let mut current = fallback;
    for event in events {
        if event.beat <= beat {
            current = event.signature();
        } else {
            break;
        }
    }
    current
}

/// A persisted macro fan-out edge.  Macro values stay normalized (0..=1),
/// while the edge carries the target parameter range and curve so the same
/// mapping can be reconstructed after reload on any plugin format.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MacroMappingContract {
    pub mapping_id: String,
    pub macro_index: u8,
    pub target_instance_id: String,
    pub target_parameter_id: String,
    #[serde(default = "zero")]
    pub min: f32,
    #[serde(default = "one")]
    pub max: f32,
    #[serde(default)]
    pub curve: f32,
    #[serde(default)]
    pub invert: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WarpMarkerContract {
    pub marker_id: String,
    pub region_id: u32,
    pub source_sample: u64,
    pub timeline_sample: u64,
    #[serde(default = "default_algorithm")]
    pub algorithm: String,
    #[serde(default)]
    pub pitch_semitones: f32,
    #[serde(default)]
    pub transient: bool,
    #[serde(default)]
    pub analysis_generation: u64,
    #[serde(default)]
    pub cache_generation: u64,
}

/// One transient hitpoint inside a region's source window, in
/// source-file samples (at the source file's native rate). Detected
/// hitpoints are analysis results the user can slice at; manual ones
/// were placed by hand. `strength` is the detector's energy-jump ratio
/// for detected points and a free-form marker for manual ones.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HitpointContract {
    pub region_id: u32,
    pub source_sample: u64,
    #[serde(default)]
    pub strength: f32,
    #[serde(default)]
    pub manual: bool,
}

/// Which continuous MIDI controller lane a clip controller event
/// belongs to. Tagged `kind` with snake_case variants, following the
/// [`ExpressionMapOutput`] precedent in this file. The derived `Ord`
/// (pitch bend before CCs, CCs by number) is the canonical lane order
/// documents are validated and sorted in.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClipControllerKind {
    PitchBend,
    Cc { number: u8 },
}

/// One continuous-controller event (pitch bend or a CC point) on a
/// track. `region_id == 0` keeps the lane track-scoped on the timeline,
/// like legacy track-scoped notes; a non-zero `region_id` binds the
/// event to that clip on the same track. `sample` is an absolute
/// timeline sample. `value` is signed pitch bend in `-8192..=8191` for
/// [`ClipControllerKind::PitchBend`] and a 7-bit `0..=127` value for
/// [`ClipControllerKind::Cc`]; validation is fail-closed per kind.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClipControllerEventContract {
    pub track_id: u32,
    #[serde(default)]
    pub region_id: u32,
    pub kind: ClipControllerKind,
    pub sample: u64,
    pub value: i32,
}

impl ClipControllerEventContract {
    pub fn validate(&self) -> Result<()> {
        if self.track_id == 0 {
            bail!("clip controller event references track 0");
        }
        match self.kind {
            ClipControllerKind::PitchBend => {
                if !(-8192..=8191).contains(&self.value) {
                    bail!("pitch-bend value {} is outside -8192..=8191", self.value);
                }
            }
            ClipControllerKind::Cc { number } => {
                if number > 127 {
                    bail!("controller number {number} is outside 0..=127");
                }
                if !(0..=127).contains(&self.value) {
                    bail!(
                        "controller {} value {} is outside 0..=127",
                        number,
                        self.value
                    );
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum RenderTargetKind {
    Track,
    Bus,
    Master,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RenderTargetContract {
    pub target_id: String,
    pub kind: RenderTargetKind,
    pub source_id: u32,
    #[serde(default)]
    pub pre_fader: bool,
    #[serde(default)]
    pub include_inserts: bool,
    #[serde(default)]
    pub include_tail: bool,
    #[serde(default)]
    pub offline_generation: u64,
}

/// Persisted identity for a track freeze render. The file itself is an asset
/// and may be missing on another machine; the metadata lets the loader mark it
/// stale instead of silently using an unrelated replacement.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FreezeArtifactContract {
    pub track_id: u32,
    pub project_generation: u64,
    pub audio_generation: u64,
    pub total_samples: u64,
    pub sample_rate: u32,
    pub path: String,
    pub content_checksum: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpenUtauVocalContract {
    pub source_path: String,
    pub rendered_audio_path: String,
    #[serde(default)]
    pub singer: String,
    #[serde(default)]
    pub source_generation: u64,
    /// Content identities make a source/render pair auditable after the
    /// project is moved, re-rendered, or edited by an external vocal tool.
    #[serde(default)]
    pub source_hash: String,
    #[serde(default)]
    pub rendered_audio_hash: String,
    #[serde(default)]
    pub rendered_audio_bytes: u64,
    #[serde(default)]
    pub rendered_sample_rate: Option<u32>,
    #[serde(default)]
    pub rendered_channels: Option<u16>,
    #[serde(default)]
    pub rendered_frames: Option<u64>,
    #[serde(default)]
    pub source_note_count: u64,
    #[serde(default)]
    pub source_singers: Vec<String>,
    /// Normalized Hirari tuning controls used to produce the rendered score.
    /// Keeping them beside the source/render hashes makes a vocal take
    /// reproducible after reload instead of treating tuning as UI-only state.
    #[serde(default = "default_tuning")]
    pub tuning: OpenUtauTuningContract,
}

/// Unscaled member-fader value for a Track Stack. Persisting this explicitly
/// avoids trying to recover it from a muted or clamped post-stack fader.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrackStackBaseVolumeContract {
    pub track_id: u32,
    pub base_volume: f32,
}

/// Persisted Track Stack topology.  The stack is a control-plane grouping;
/// DSP routing remains owned by the native engine after hydration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrackStackContract {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub member_track_ids: Vec<u32>,
    #[serde(default = "one")]
    pub master_gain: f32,
    #[serde(default)]
    pub collapsed: bool,
    /// Folder-track mute/solo state. The engine applies these to the
    /// member tracks' runtime mute/solo flags; skip-if-false keeps
    /// legacy documents byte-identical.
    #[serde(default, skip_serializing_if = "crate::project_contracts::is_false")]
    pub muted: bool,
    #[serde(default, skip_serializing_if = "crate::project_contracts::is_false")]
    pub solo: bool,
}

/// Persisted VCA control topology. Unlike an audio bus, a VCA multiplies
/// member track faders without creating an audio summing node.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VcaGroupContract {
    pub id: u32,
    #[serde(default = "one")]
    pub gain: f32,
    #[serde(default)]
    pub track_ids: Vec<u32>,
}

impl VcaGroupContract {
    pub fn validate(&self) -> Result<()> {
        // `windows(2)` only catches adjacent repeats. Hydration assigns the
        // members through a set, so `[7, 8, 7]` would silently collapse to two
        // members after a save that accepted it.
        let mut members = HashSet::with_capacity(self.track_ids.len());
        if self.id == 0
            || !self.gain.is_finite()
            || !(0.0..=8.0).contains(&self.gain)
            || self.track_ids.contains(&0)
            || !self
                .track_ids
                .iter()
                .all(|track_id| members.insert(*track_id))
        {
            bail!("invalid VCA group");
        }
        Ok(())
    }
}

/// One track's chord-track-follow opt-in. This is the control-plane
/// mirror element for [`crate::project::ProjectTrack::follow_chord_track`]:
/// the document carries the flag on the track itself (skip-if-false, so
/// legacy files are byte-identical), while the running core keeps the
/// follower set in one sorted table that save overlays onto the
/// document tracks and load restores through
/// `restore_chord_follow_tracks_json`, mirroring the groove/marker
/// snapshot precedent. Follow is apply-on-demand only (see
/// `apply_chord_follow_to_track`); it never harmonizes live playback.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrackChordFollowContract {
    pub track_id: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub follow_chord_track: bool,
}

impl TrackChordFollowContract {
    pub fn validate(&self) -> Result<()> {
        if self.track_id == 0 {
            bail!("invalid chord-follow track id");
        }
        Ok(())
    }
}
