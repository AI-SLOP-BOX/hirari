

/// Largest packed track color: `0x00RRGGBB`. The top byte is reserved
/// (alpha / future flags), so a color above this bound is not representable
/// and every admission path (live setter, mirror restore, document
/// validation) refuses it instead of silently masking it.
pub const MAX_TRACK_COLOR: u32 = 0x00FF_FFFF;

/// One track's visual attributes: an optional packed `0x00RRGGBB` color
/// and a hide flag. This is the control-plane mirror element for
/// [`crate::project::ProjectTrack::color`] / `hidden`, mirroring
/// [`TrackChordFollowContract`]: the document carries the attributes on
/// the track itself (skip-if-none/false, so legacy files are
/// byte-identical), while the running core keeps them in one sorted
/// table that save overlays onto the document tracks and load restores
/// with native-id remapping. No row means the defaults (`color: None`,
/// `hidden: false`); the UI's palette-by-index fallback is unchanged.
/// Hide is purely a document/mirror attribute in this wave — arrange
/// filtering is a later UI wave, and the native engine is untouched.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrackVisualContract {
    pub track_id: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u32>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
}

impl TrackVisualContract {
    pub fn validate(&self) -> Result<()> {
        if self.track_id == 0 || self.color.is_some_and(|color| color > MAX_TRACK_COLOR) {
            bail!("invalid track visual");
        }
        Ok(())
    }
}

/// Input-monitor mode codes persisted on each document track. Auto (0)
/// is the default every fresh track starts in, so the document field
/// skips serialization at zero and legacy documents stay byte-identical;
/// the engine stores the same codes in its per-track realtime runtime
/// (`crate::track_runtime::INPUT_MONITOR_*`).
pub const INPUT_MONITOR_MODE_AUTO: u8 = 0;
pub const INPUT_MONITOR_MODE_IN: u8 = 1;
pub const INPUT_MONITOR_MODE_OFF: u8 = 2;

/// One track's input-monitor mode. This is the control-plane mirror
/// element for [`crate::project::ProjectTrack::input_monitor_mode`],
/// mirroring [`TrackVisualContract`]: the document carries the mode on
/// the track itself (skip-if-Auto), while the running core keeps the
/// non-default modes in one sorted table that save overlays onto the
/// document tracks and load restores with native-id remapping before
/// pushing each mode back into the engine runtime. No row means Auto.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrackInputMonitorContract {
    pub track_id: u32,
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub input_monitor_mode: u8,
}

impl TrackInputMonitorContract {
    pub fn validate(&self) -> Result<()> {
        if self.track_id == 0 || self.input_monitor_mode > INPUT_MONITOR_MODE_OFF {
            bail!("invalid track input monitor mode");
        }
        Ok(())
    }
}

/// One track's deactivation flag. This is the control-plane mirror
/// element for [`crate::project::ProjectTrack::deactivated`],
/// mirroring [`TrackInputMonitorContract`]: the document carries the
/// flag on the track itself (skip-if-false), while the running core
/// keeps the deactivated tracks in one sorted table that save overlays
/// onto the document tracks and load restores with native-id remapping
/// before pushing each flag back into the engine runtime, whose gate
/// silences the track (no audio, no DSP/plugins, frozen playback
/// included) without touching its data. No row means active. The flag
/// is a plain bool, so every value is representable and no range bound
/// is needed beyond the track id.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrackDeactivatedContract {
    pub track_id: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub deactivated: bool,
}

impl TrackDeactivatedContract {
    pub fn validate(&self) -> Result<()> {
        if self.track_id == 0 {
            bail!("invalid track deactivation");
        }
        Ok(())
    }
}

pub(crate) fn is_false(value: &bool) -> bool {
    !*value
}

pub(crate) fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

pub(crate) fn is_zero_u8(value: &u8) -> bool {
    *value == 0
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MarkerContract {
    pub id: u32,
    pub label: String,
    pub beat: f64,
    #[serde(default)]
    pub color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_beat: Option<f64>,
}

impl MarkerContract {
    pub fn validate(&self) -> Result<()> {
        if self.id == 0
            || self.label.trim().is_empty()
            || self.label.len() > 128
            || self.label.contains('\0')
            || !self.beat.is_finite()
            || self.beat < 0.0
            || self.color.len() > 32
            || self.color.contains('\0')
            || self
                .end_beat
                .is_some_and(|end| !end.is_finite() || end <= self.beat)
        {
            bail!("invalid arrangement marker");
        }
        Ok(())
    }
}

/// Ticks per beat used by groove templates. Matches the engine clock
/// (`MusicalTime::TICKS_PER_BEAT`) and the MIDI quantizer, so a groove
/// point's ±240 tick clamp is one 16th note at 960 PPQN.
pub const GROOVE_TICKS_PER_BEAT: u64 = 960;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GroovePointContract {
    pub source_tick: u64,
    pub tick_offset: i32,
    #[serde(default = "one")]
    pub velocity_mult: f32,
}

/// A named groove template: per-grid-line timing/velocity offsets in
/// 960-PPQN ticks, persisted beside the markers. `length_ticks == 0`
/// keeps the legacy absolute semantics (points apply by absolute tick);
/// a positive length wraps the template every cycle.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GrooveMapContract {
    pub id: u32,
    pub name: String,
    #[serde(default)]
    pub points: Vec<GroovePointContract>,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub length_ticks: u64,
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

impl GrooveMapContract {
    pub fn validate(&self) -> Result<()> {
        if self.id == 0
            || self.name.trim().is_empty()
            || self.name.len() > 128
            || self.name.contains('\0')
            || self.points.is_empty()
            || self.points.len() > 1_000_000
        {
            bail!("invalid groove template");
        }
        for (index, point) in self.points.iter().enumerate() {
            if !point.velocity_mult.is_finite()
                || !(0.0..=4.0).contains(&point.velocity_mult)
                || !(-240..=240).contains(&point.tick_offset)
            {
                bail!("invalid groove point in template {}", self.id);
            }
            if index > 0 && point.source_tick <= self.points[index - 1].source_tick {
                bail!(
                    "groove template {} points are not strictly increasing",
                    self.id
                );
            }
        }
        if self.length_ticks != 0
            && self
                .points
                .last()
                .is_some_and(|last| self.length_ticks <= last.source_tick)
        {
            bail!(
                "groove template {} length does not exceed its last point",
                self.id
            );
        }
        Ok(())
    }
}

/// One arranger track segment: a named time range the arranger surface
/// edits and the section primitives (move / delete / repeat) operate on.
/// Ranges are half-open `[start_sample, end_sample)` and never overlap.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArrangerSectionContract {
    pub id: u32,
    pub name: String,
    pub start_sample: u64,
    pub end_sample: u64,
}

impl ArrangerSectionContract {
    pub fn validate(&self) -> Result<()> {
        if self.id == 0
            || self.name.trim().is_empty()
            || self.name.len() > 128
            || self.name.contains('\0')
            || self.end_sample <= self.start_sample
        {
            bail!("invalid arranger section");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpenUtauTuningContract {
    #[serde(default = "default_tuning_value")]
    pub scoop: f32,
    #[serde(default = "default_tuning_value")]
    pub vibrato: f32,
    #[serde(default = "default_tuning_value")]
    pub dynamics: f32,
    #[serde(default = "default_tuning_value")]
    pub consonants: f32,
}

impl Default for OpenUtauTuningContract {
    fn default() -> Self {
        default_tuning()
    }
}

fn default_tuning_value() -> f32 {
    0.5
}
fn default_tuning() -> OpenUtauTuningContract {
    OpenUtauTuningContract {
        scoop: 0.35,
        vibrato: 0.45,
        dynamics: 0.60,
        consonants: 0.50,
    }
}

/// A recorded take available to the non-destructive comp editor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompTakeContract {
    pub id: u32,
    pub name: String,
    pub start_sample: u64,
    pub end_sample: u64,
    #[serde(default)]
    pub regions: Vec<CompTakeRegionContract>,
    /// MIDI comp-lane form (batch 420): exactly one region binding
    /// `{track_id, region_id: 0}` (the track-scoped lane). Audio
    /// takes keep `lane == false` with native-region links only.
    #[serde(default, skip_serializing_if = "is_false")]
    pub lane: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompTakeRegionContract {
    pub track_id: u32,
    pub region_id: u32,
}

impl CompTakeContract {
    pub fn validate(&self) -> Result<()> {
        let regions_valid = if self.lane {
            self.regions.len() == 1
                && self.regions[0].track_id != 0
                && self.regions[0].region_id == 0
        } else {
            self.regions
                .iter()
                .all(|region| region.track_id != 0 && region.region_id != 0)
        };
        if self.id == 0
            || self.name.trim().is_empty()
            || self.name.contains('\0')
            || self.name.len() > 128
            || self.end_sample <= self.start_sample
            || !regions_valid
            || self.regions.iter().enumerate().any(|(index, region)| {
                self.regions[..index]
                    .iter()
                    .any(|previous| previous == region)
            })
        {
            bail!("invalid comp take metadata");
        }
        Ok(())
    }
}

/// One non-destructive section selected from a recorded take.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompSegmentContract {
    pub take_id: u32,
    pub start_sample: u64,
    pub length_samples: u64,
    #[serde(default)]
    pub crossfade_samples: u32,
}

impl CompSegmentContract {
    pub fn validate(&self) -> Result<()> {
        if self.take_id == 0
            || self.length_samples == 0
            || self.crossfade_samples as u64 > self.length_samples
            || self.start_sample.checked_add(self.length_samples).is_none()
        {
            bail!("invalid comp segment bounds");
        }
        Ok(())
    }
}

fn zero() -> f32 {
    0.0
}
fn one() -> f32 {
    1.0
}
fn default_algorithm() -> String {
    "elastic".to_string()
}

include!("../project_contracts_validation.rs");

#[cfg(test)]
#[path = "../project_contracts_tests.rs"]
mod project_contracts_tests;

#[cfg(test)]
mod key_signature_tests {
    use super::*;

    fn tonic_text(signature: KeySignatureContract) -> String {
        let (letter, alter) = signature.tonic_spelling();
        let suffix = match alter {
            -1 => "b",
            1 => "#",
            _ => "",
        };
        format!("{letter}{suffix}")
    }

    #[test]
    fn all_fifteen_major_and_natural_minor_signatures_derive() {
        // The full fifths table: Cb..C# major and their relative
        // natural minors (signature alterations are shared per pair).
        let major_names = [
            "Cb", "Gb", "Db", "Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E", "B", "F#", "C#",
        ];
        let minor_names = [
            "Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E", "B", "F#", "C#", "G#", "D#", "A#",
        ];
        for (index, fifths) in (-7..=7).enumerate() {
            for mode in [KeySignatureMode::Major, KeySignatureMode::Minor] {
                let signature =
                    KeySignatureContract::from_fifths(fifths, mode).expect("fifths in range");
                signature.validate().expect("constructed signature validates");
                let expected_pc = (7 * i32::from(fifths)).rem_euclid(12);
                let expected_pc = match mode {
                    KeySignatureMode::Major => expected_pc,
                    KeySignatureMode::Minor => (expected_pc + 9).rem_euclid(12),
                };
                assert_eq!(signature.tonic_pitch_class() as i32, expected_pc, "{signature:?}");
                assert_eq!(
                    signature.sharp_count() + signature.flat_count(),
                    fifths.unsigned_abs() as u8,
                    "{signature:?} signature count"
                );
                assert_eq!(
                    signature.signature_alterations().len(),
                    fifths.unsigned_abs() as usize,
                    "{signature:?} altered letters"
                );
                let expected_name = match mode {
                    KeySignatureMode::Major => major_names[index],
                    KeySignatureMode::Minor => minor_names[index],
                };
                assert_eq!(tonic_text(signature), expected_name, "{signature:?}");
                assert_eq!(
                    signature.to_tonal_scale().0,
                    signature.tonic_pitch_class(),
                    "{signature:?} tonal round trip"
                );
            }
        }
        // Endpoints and canonical signature orders.
        let eb = KeySignatureContract::from_fifths(-3, KeySignatureMode::Major).unwrap();
        assert_eq!(eb.signature_alterations(), vec![('B', -1), ('E', -1), ('A', -1)]);
        assert_eq!(eb.tonic_name(), "Eb major");
        let a_sharp_major =
            KeySignatureContract::from_fifths(7, KeySignatureMode::Major).unwrap();
        assert_eq!(
            a_sharp_major.signature_alterations(),
            vec![
                ('F', 1),
                ('C', 1),
                ('G', 1),
                ('D', 1),
                ('A', 1),
                ('E', 1),
                ('B', 1)
            ]
        );
        assert_eq!(a_sharp_major.tonic_name(), "C# major");
        let c_minor = KeySignatureContract::from_fifths(-3, KeySignatureMode::Minor).unwrap();
        assert_eq!(c_minor.tonic_name(), "C minor");
        assert!(KeySignatureContract::from_fifths(8, KeySignatureMode::Major).is_none());
        assert!(KeySignatureContract::from_fifths(-8, KeySignatureMode::Minor).is_none());
        let invalid = KeySignatureContract {
            fifths: 8,
            mode: KeySignatureMode::Major,
        };
        assert!(invalid.validate().is_err());
    }

    #[test]
    fn spelling_is_in_key_then_natural_then_key_directed() {
        // Every pitch class under every major signature: the spelling
        // reproduces the pitch class, exactly seven pitch classes are
        // diatonic (no accidental), and out-of-key accidentals follow
        // the key direction.
        for fifths in -7..=7 {
            let signature =
                KeySignatureContract::from_fifths(fifths, KeySignatureMode::Major).unwrap();
            let mut diatonic = 0;
            for pc in 0..12u8 {
                let spelling = signature.spelling(72 + pc);
                let spelled_pc = (KEY_NATURAL_PCS[spelling.letter_index as usize]
                    + i32::from(spelling.alter))
                .rem_euclid(12);
                assert_eq!(spelled_pc, i32::from(pc), "fifths {fifths} pc {pc}");
                if spelling.accidental.is_none() {
                    diatonic += 1;
                } else if KEY_NATURAL_PCS.contains(&i32::from(pc)) {
                    assert_eq!(
                        spelling.accidental,
                        Some(NotationAccidental::Natural),
                        "fifths {fifths} white pc {pc}"
                    );
                    assert_eq!(spelling.alter, 0, "fifths {fifths} pc {pc}");
                } else if fifths >= 0 {
                    assert_eq!(
                        spelling.accidental,
                        Some(NotationAccidental::Sharp),
                        "fifths {fifths} black pc {pc}"
                    );
                } else {
                    assert_eq!(
                        spelling.accidental,
                        Some(NotationAccidental::Flat),
                        "fifths {fifths} black pc {pc}"
                    );
                }
            }
            assert_eq!(diatonic, 7, "fifths {fifths} must have seven diatonic pcs");
        }

        // Flat key (Eb major): Eb is in key on the E row, Db/Gb are
        // flats on their own letters, E natural cancels the signature.
        let eb = KeySignatureContract::from_fifths(-3, KeySignatureMode::Major).unwrap();
        let spelled_eb = eb.spelling(63);
        assert_eq!(spelled_eb.letter, 'E');
        assert_eq!(spelled_eb.alter, -1);
        assert_eq!(spelled_eb.accidental, None);
        assert_eq!(spelled_eb.diatonic_step, 2, "Eb4 paints on the E4 row");
        assert_eq!(eb.spelling(61).letter, 'D');
        assert_eq!(eb.spelling(61).accidental, Some(NotationAccidental::Flat));
        assert_eq!(eb.spelling(61).diatonic_step, 1, "Db4 paints on the D4 row");
        assert_eq!(eb.spelling(66).letter, 'G');
        assert_eq!(eb.spelling(66).accidental, Some(NotationAccidental::Flat));
        assert_eq!(eb.spelling(64).letter, 'E');
        assert_eq!(
            eb.spelling(64).accidental,
            Some(NotationAccidental::Natural)
        );
        // Sharp key (G major): F# is in key with no glyph, F natural
        // cancels, other black keys sharpen.
        let g = KeySignatureContract::from_fifths(1, KeySignatureMode::Major).unwrap();
        assert_eq!(g.spelling(66).letter, 'F');
        assert_eq!(g.spelling(66).accidental, None);
        assert_eq!(
            g.spelling(65).accidental,
            Some(NotationAccidental::Natural)
        );
        assert_eq!(g.spelling(61).accidental, Some(NotationAccidental::Sharp));
        // Extreme signatures: Fb/E# are diatonic letters, not naturals
        // on the neighbouring row.
        let cb = KeySignatureContract::from_fifths(-7, KeySignatureMode::Major).unwrap();
        assert_eq!(cb.spelling(64).letter, 'F');
        assert_eq!(cb.spelling(64).alter, -1);
        assert_eq!(cb.spelling(64).accidental, None);
        let c_sharp = KeySignatureContract::from_fifths(7, KeySignatureMode::Major).unwrap();
        assert_eq!(c_sharp.spelling(65).letter, 'E');
        assert_eq!(c_sharp.spelling(65).alter, 1);
        assert_eq!(c_sharp.spelling(65).accidental, None);
        // ASCII glyphs.
        assert_eq!(NotationAccidental::Sharp.symbol(), "#");
        assert_eq!(NotationAccidental::Flat.symbol(), "b");
    }

    #[test]
    fn derivation_from_the_persisted_tonal_state() {
        // Major/minor tonics round-trip through the pitch-class root
        // under the canonical KEY spellings.
        for pc in 0..12u8 {
            for mode in [KeySignatureMode::Major, KeySignatureMode::Minor] {
                let signature = KeySignatureContract::from_tonic_pitch_class(pc, mode)
                    .expect("every pitch class has a canonical signature");
                let (root, scale_type) = signature.to_tonal_scale();
                assert_eq!(root, pc, "pc {pc} mode {mode:?}");
                assert_eq!(
                    KeySignatureContract::from_tonal_scale(i32::from(root), scale_type),
                    Some(signature),
                    "pc {pc} mode {mode:?}"
                );
            }
        }
        // Eb minor is the six-flat signature, not six sharps, even
        // though both share the pitch classes of the relative pair.
        let eb_minor = KeySignatureContract::from_tonal_scale(3, 1).unwrap();
        assert_eq!(eb_minor.fifths, -6);
        assert_eq!(eb_minor.mode, KeySignatureMode::Minor);
        // C# major follows the KEY cycler's C# spelling (seven sharps).
        assert_eq!(KeySignatureContract::from_tonal_scale(1, 0).unwrap().fifths, 7);
        // Modal projections onto their relative major/minor signatures.
        for (root, scale_type, fifths) in [
            (2, 4, 0),  // D Dorian -> C major signature
            (4, 5, 0),  // E Phrygian -> C major signature
            (5, 6, 0),  // F Lydian -> C major signature
            (7, 7, 0),  // G Mixolydian -> C major signature
            (11, 9, 0), // B Locrian -> C major signature
            (9, 2, 0),  // A harmonic minor -> C major signature
            (9, 3, 0),  // A melodic minor -> C major signature
            (9, 10, 3), // A pentatonic major is its own relative major below
        ] {
            let signature = KeySignatureContract::from_tonal_scale(root, scale_type)
                .expect("supported scale type");
            if scale_type == 10 {
                // Pentatonic major on A: A major signature (3 sharps).
                assert_eq!(signature.fifths, 3);
            } else {
                assert_eq!(signature.fifths, fifths, "root {root} scale {scale_type}");
            }
        }
        // Negative roots fold like the tonal state itself.
        assert_eq!(
            KeySignatureContract::from_tonal_scale(-1, 0),
            KeySignatureContract::from_tonal_scale(11, 0)
        );
        assert!(KeySignatureContract::from_tonal_scale(0, 12).is_none());
        assert!(KeySignatureContract::from_tonic_pitch_class(12, KeySignatureMode::Major).is_none());
    }

    #[test]
    fn contract_serde_round_trips_and_defaults_to_c_major() {
        let signature = KeySignatureContract::from_fifths(-3, KeySignatureMode::Minor).unwrap();
        let json = serde_json::to_string(&signature).unwrap();
        assert_eq!(json, r#"{"fifths":-3,"mode":"minor"}"#);
        let parsed: KeySignatureContract = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, signature);
        assert_eq!(
            KeySignatureContract::default(),
            KeySignatureContract {
                fifths: 0,
                mode: KeySignatureMode::Major
            }
        );
    }
}

#[cfg(test)]
mod aux_route_contract_tests {
    use super::*;

    fn route(source_bus_index: u32) -> AudioRouteContract {
        AudioRouteContract {
            source_id: 21,
            destination_id: 22,
            gain: 0.75,
            send: false,
            pre_fader: false,
            source_bus_index,
            source_plugin_index: 0,
        }
    }

    #[test]
    fn main_bus_index_is_legacy_byte_identical_and_defaults_to_zero() {
        // Legacy documents carry no bus key: parsing fills main bus 0,
        // and serializing a main-bus route omits the key again, so
        // pre-existing files round-trip byte-identically.
        let legacy: AudioRouteContract = serde_json::from_str(
            r#"{"source_id":21,"destination_id":22,"gain":0.75,"send":false,"pre_fader":false}"#,
        )
        .expect("legacy route parses");
        assert_eq!(legacy.source_bus_index, 0);
        let text = serde_json::to_string(&legacy).expect("legacy route serializes");
        assert_eq!(
            text,
            r#"{"source_id":21,"destination_id":22,"gain":0.75,"send":false,"pre_fader":false}"#,
            "main-bus routes must not grow a bus key"
        );
        assert_eq!(legacy, route(0));
    }

    #[test]
    fn aux_bus_index_round_trips_and_validates_its_range() {
        for bus in 1..=MAX_AUX_ROUTE_BUS_INDEX {
            let expected = route(bus);
            let text = serde_json::to_string(&expected).expect("aux route serializes");
            assert!(
                text.contains(&format!("\"source_bus_index\":{bus}")),
                "aux bus index must serialize: {text}"
            );
            let parsed: AudioRouteContract =
                serde_json::from_str(&text).expect("aux route reparses");
            assert_eq!(parsed, expected);
            expected.validate().expect("staged aux bus validates");
        }
        route(0).validate().expect("main bus validates");
        assert!(
            route(MAX_AUX_ROUTE_BUS_INDEX + 1).validate().is_err(),
            "a bus past the staged planes is unrepresentable"
        );
    }

    #[test]
    fn aux_route_plugin_index_round_trips_and_requires_a_bus_index() {
        // The slot identity rides beside the bus index: slot 0 (the
        // common case) stays omitted like the main-bus index, a later
        // chain slot serializes explicitly.
        let slotted = AudioRouteContract {
            source_plugin_index: 2,
            ..route(1)
        };
        let text = serde_json::to_string(&slotted).expect("slotted aux route serializes");
        assert!(text.contains("\"source_plugin_index\":2"), "{text}");
        assert!(text.contains("\"source_bus_index\":1"), "{text}");
        let parsed: AudioRouteContract =
            serde_json::from_str(&text).expect("slotted aux route reparses");
        assert_eq!(parsed, slotted);
        slotted.validate().expect("bus-indexed slot validates");
        // A slot index on a main-bus route has no persisted meaning:
        // the kernel snapshot never emits it, so admitting it would
        // lose the slot silently on the next save.
        let orphan_slot = AudioRouteContract {
            source_plugin_index: 2,
            ..route(0)
        };
        assert!(
            orphan_slot.validate().is_err(),
            "a plug-in index without a bus index is unrepresentable"
        );
    }

    #[test]
    fn aux_binding_registry_replaces_in_place_and_rejects_unrepresentable() {
        // Unique engine key per test run segment: the registry is
        // process-wide, and clear restores isolation afterwards.
        let engine_key = 0x4155_5852_4f55_5453usize.wrapping_add(std::process::id() as usize);
        clear_aux_output_bindings_for_engine(engine_key);
        let binding = AuxOutputBinding {
            engine_key,
            source_track_id: 7,
            plugin_index: 1,
            source_bus_index: 2,
            destination_track_id: 9,
            gain: 1.0,
        };
        assert!(register_aux_output_binding(binding));
        assert_eq!(aux_output_bindings_for_engine(engine_key), vec![binding]);
        assert!(aux_output_binding_count() >= 1, "fast-path counter must move");

        // Idempotent re-register (ENABLE OUTPUTS second run) replaces
        // the destination in place instead of stacking a duplicate.
        let rebound = AuxOutputBinding {
            destination_track_id: 11,
            gain: 0.5,
            ..binding
        };
        assert!(register_aux_output_binding(rebound));
        assert_eq!(aux_output_bindings_for_engine(engine_key), vec![rebound]);

        // A second bus for the same slot is a distinct binding.
        let second_bus = AuxOutputBinding {
            source_bus_index: 3,
            destination_track_id: 12,
            ..binding
        };
        assert!(register_aux_output_binding(second_bus));
        assert_eq!(aux_output_bindings_for_engine(engine_key).len(), 2);

        // Unrepresentable bindings are refused, never clamped.
        for bad in [
            AuxOutputBinding { engine_key: 0, ..binding },
            AuxOutputBinding { source_track_id: 0, ..binding },
            AuxOutputBinding { destination_track_id: 0, ..binding },
            AuxOutputBinding { destination_track_id: 7, ..binding },
            AuxOutputBinding { source_bus_index: 0, ..binding },
            AuxOutputBinding {
                source_bus_index: MAX_AUX_ROUTE_BUS_INDEX + 1,
                ..binding
            },
            AuxOutputBinding { gain: 0.0, ..binding },
            AuxOutputBinding { gain: f32::NAN, ..binding },
        ] {
            assert!(!register_aux_output_binding(bad), "must refuse {bad:?}");
        }
        assert_eq!(
            aux_output_bindings_for_engine(engine_key).len(),
            2,
            "refusals must not mutate the registry"
        );

        // Another engine's key never observes these bindings.
        assert!(aux_output_bindings_for_engine(engine_key + 1).is_empty());
        clear_aux_output_bindings_for_engine(engine_key);
        assert!(aux_output_bindings_for_engine(engine_key).is_empty());
    }
}
