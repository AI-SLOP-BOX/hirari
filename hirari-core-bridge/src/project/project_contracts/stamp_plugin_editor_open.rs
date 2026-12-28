

pub(crate) fn stamp_plugin_editor_open(
    plugins: &mut [PluginInstanceContract],
    open: &mut std::collections::HashMap<(u32, u32), PluginEditorOpenIdentity>,
) {
    let mut matched = std::collections::HashSet::new();
    for plugin in plugins.iter_mut() {
        let key = (plugin.track_id, plugin.slot_index);
        plugin.editor_open = open
            .get(&key)
            .is_some_and(|identity| identity.matches_instance(plugin));
        if plugin.editor_open {
            matched.insert(key);
        }
    }
    open.retain(|key, _| matched.contains(key));
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MidiLearnMappingContract {
    pub mapping_id: String,
    pub device_id: String,
    pub channel: u8,
    pub controller: u16,
    pub target_instance_id: String,
    pub target_parameter_id: String,
    #[serde(default = "zero")]
    pub min: f32,
    #[serde(default = "one")]
    pub max: f32,
    #[serde(default)]
    pub curve: f32,
    #[serde(default)]
    pub pickup: bool,
    #[serde(default)]
    pub macro_group: Option<String>,
}

/// A scheduled note is part of the project document, not transient engine
/// state. Keeping the primitive representation here lets every host surface
/// (GUI, CLI, history and reload) use the same validation rules.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MidiNoteContract {
    pub track_id: u32,
    /// Owning arrangement region. Zero keeps compatibility with legacy
    /// track-scoped MIDI notes that predate region ownership.
    #[serde(default)]
    pub region_id: u32,
    pub pitch: u8,
    /// Original MIDI channel (zero-based). The audio scheduler currently
    /// plays notes through their owning track, while MIDI import/export keeps
    /// this source channel for lossless file round trips.
    #[serde(default)]
    pub midi_channel: u8,
    /// Expression-map articulation identity carried into the realtime MIDI
    /// stream. Zero is the instrument's default articulation.
    #[serde(default)]
    pub articulation: u8,
    pub velocity: u8,
    pub start_sample: u64,
    pub length_samples: u64,
    /// Optional vocal lyric preserved by OpenUtau import. Ordinary MIDI
    /// notes keep this empty while sharing the same canonical timeline model.
    #[serde(default)]
    pub lyric: String,
    /// Optional per-note vocal articulation shared by OpenUtau and native
    /// vocal editors. Pitch offsets are stored in cents at normalized points.
    #[serde(default)]
    pub phoneme: String,
    #[serde(default)]
    pub pitch_curve_cents: Vec<i16>,
    #[serde(default)]
    pub vibrato_depth_cents: u16,
    /// Per-note vibrato rate in millihertz. Kept in the project contract so
    /// the piano-roll value survives native project save/reload without a UI
    /// sidecar being treated as authoritative.
    #[serde(default = "default_midi_vibrato_rate_millihz")]
    pub vibrato_rate_millihz: u16,
    #[serde(default)]
    pub portamento_samples: u32,
    #[serde(default = "default_note_probability")]
    pub probability: u8,
    #[serde(default = "default_note_repeat_count")]
    pub repeat_count: u16,
    /// Comp-lane take that captured this note during cycle recording
    /// (batch 420 foundation). Zero = untagged (legacy notes,
    /// single-pass recordings, or a since-removed take); playback
    /// ignores it until the comp note filter lands.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub take_id: u32,
    /// Notation voice (batch 453): 0 = voice 1 (the single-voice
    /// default every legacy note paints/blocks as); 1..=3 = voices
    /// 2..=4, which stem/beam independently in the score (odd voices
    /// stem up, even voices stem down). Playback ignores it — it is
    /// pure notation authorship, like `lyric`. Serialized only when
    /// nonzero, so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub voice: u8,
    /// Grace (ornament) flag (batch 456): the note paints as a
    /// small slashed head in notation and never beams/chords/
    /// tuplets. Playback ignores it — it is pure notation
    /// authorship, like `voice`. Serialized only when true, so
    /// legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub grace: bool,
    /// Muted (batch 1119): muted notes stay in the project and editors
    /// (painted dimmed in the piano roll) but are excluded from the
    /// scheduled playback snapshot. Serialized only when true, so
    /// legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub muted: bool,
    /// Per-note stem-direction override (batch 479): `Some(true)`
    /// forces stem up, `Some(false)` forces stem down, `None`
    /// follows the voice/middle-line rules. Notation authorship
    /// only (playback ignores it); in a beamed group the FIRST
    /// member's override speaks for the whole beam (batch 507).
    /// Serialized only when set, so legacy documents stay
    /// byte-identical.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stem_up: Option<bool>,
    /// Fermata (hold) mark (batch 495): notation authorship only
    /// (playback ignores it, like `voice`). Serialized only when
    /// true, so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fermata: bool,
    /// Volta (first/second ending) role (batch 566): 0 = none,
    /// 1 = first ending starts here, 2 = second ending starts
    /// here. Notation authorship only (playback ignores it);
    /// serialized only when nonzero, so legacy documents stay
    /// byte-identical.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub volta: u8,
    /// Slur phrase start (batch 496): notation authorship only.
    /// Pairs with the next slur_end in the same staff/voice.
    #[serde(default, skip_serializing_if = "is_false")]
    pub slur_start: bool,
    /// Slur phrase end (batch 496).
    #[serde(default, skip_serializing_if = "is_false")]
    pub slur_end: bool,
    /// Hairpin (crescendo/decrescendo) span role (batch 498):
    /// 0 = none, 1 = crescendo start, 2 = crescendo end,
    /// 3 = decrescendo start, 4 = decrescendo end. A start pairs
    /// with the next same-direction end in the same staff/voice.
    /// Notation authorship only (playback ignores it, like
    /// `voice`); serialized only when nonzero, so legacy
    /// documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub hairpin: u8,
    /// Breath mark (batch 499): notation authorship only
    /// (playback ignores it, like `voice`). Serialized only when
    /// true, so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub breath: bool,
    /// Ottava span role (batch 502): 0 = none, 1 = 8va start,
    /// 2 = 8va end, 3 = 8vb start, 4 = 8vb end. Spanned notes
    /// DISPLAY an octave displaced (8va heads sit 7 diatonic
    /// steps lower; playback ignores it — it is pure notation
    /// authorship, like `voice`). Serialized only when nonzero,
    /// so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub ottava: u8,
    /// Ornament mark (batch 511): 0 = none, 1 = trill,
    /// 2 = turn, 3 = inverted turn, 4 = mordent (with stroke),
    /// 5 = inverted mordent, 6 = shake, 7 = schleifer.
    /// Notation authorship only
    /// (playback ignores it, like `voice`). Serialized only
    /// when nonzero, so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub ornament: u8,
    /// Arpeggio mark (batch 514): the note's chord paints a
    /// wavy arpeggiation line. Notation authorship only
    /// (playback ignores it, like `voice`). Serialized only
    /// when true, so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub arpeggio: bool,
    /// Tremolo slash count (batch 516): 0 = none, 1..=3 =
    /// one/two/three diagonal slashes across the stem.
    /// Notation authorship only (playback ignores it, like
    /// `voice`). Serialized only when nonzero, so legacy
    /// documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub tremolo: u8,
    /// Glissando span start (batch 517): notation authorship
    /// only. Pairs with the next gliss_end in the same
    /// staff/voice. Serialized only when true, so legacy
    /// documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub gliss_start: bool,
    /// Glissando span end (batch 517).
    #[serde(default, skip_serializing_if = "is_false")]
    pub gliss_end: bool,
    /// Cue note (batch 518): the note paints with a smaller
    /// head, like a cue-sized reminder. Notation authorship
    /// only (playback ignores it, like `voice`). Serialized
    /// only when true, so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub cue: bool,
    /// Harmonic notehead (batch 519): the head paints as a
    /// diamond. Notation authorship only (playback ignores
    /// it, like `voice`). Serialized only when true, so
    /// legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub harmonic: bool,
    /// Fingering digit (batch 522): 0 = none, 1..=5 = the
    /// suggested finger, painted above the head. Notation
    /// authorship only (playback ignores it, like `voice`).
    /// Serialized only when nonzero, so legacy documents stay
    /// byte-identical.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub fingering: u8,
    /// Laissez-vibrer (let-ring) mark (batch 526): an open arc
    /// opposite the stem. Notation authorship only (playback
    /// ignores it, like `voice`). Serialized only when true,
    /// so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub let_ring: bool,
    /// Slash notehead (batch 531): the head paints as a
    /// diagonal slash (rhythmic notation). Notation authorship
    /// only (playback ignores it, like `voice`). Serialized
    /// only when true, so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub slash_head: bool,
    /// String number (batch 532): 0 = none, 1..=6 = circled
    /// string digit. Notation authorship only (playback
    /// ignores it, like `voice`). Serialized only when
    /// nonzero, so legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub string_number: u8,
    /// Parenthesized note (batch 533): parentheses paint
    /// around the head (optional/editorial note). Notation
    /// authorship only (playback ignores it, like `voice`).
    /// Serialized only when true, so legacy documents stay
    /// byte-identical.
    #[serde(default, skip_serializing_if = "is_false")]
    pub parenthesized: bool,
    /// Per-note expression curves (Note Expression / MPE editing): each
    /// entry pairs one parameter (Pitch, Pressure, Timbre or a MIDI
    /// controller 0..=127) with its points, ordered by `offset_samples`
    /// from the note start inside the note with normalized -1..=1 values.
    /// Playback ignores them in v1 (declared): this is project authorship
    /// that undo, save and reload preserve. Serialized only when set, so
    /// legacy documents stay byte-identical.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub note_expression: Vec<(NoteExpressionParameter, Vec<NoteExpressionPoint>)>,
}

/// MIDI messages emitted for an articulation at note-on or note-off.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExpressionMapOutput {
    KeySwitch {
        note: u8,
        velocity: u8,
        /// Zero means a latched switch (legacy behavior); positive values are
        /// released after this many 960-PPQN ticks.
        #[serde(default)]
        length_ticks: u32,
    },
    ProgramChange {
        bank_msb: Option<u8>,
        bank_lsb: Option<u8>,
        program: u8,
    },
    ControlChange {
        controller: u8,
        value: u8,
    },
    ChannelPressure {
        value: u8,
    },
    PitchBend {
        value: i16,
    },
}

impl ExpressionMapOutput {
    pub fn validate(&self) -> bool {
        match self {
            Self::KeySwitch {
                note,
                velocity,
                length_ticks,
            } => *note < 128 && (1..=127).contains(velocity) && *length_ticks <= 96_000,
            Self::ProgramChange {
                bank_msb,
                bank_lsb,
                program,
            } => {
                bank_msb.is_none_or(|value| value < 128)
                    && bank_lsb.is_none_or(|value| value < 128)
                    && *program < 128
            }
            Self::ControlChange { controller, value } => *controller < 128 && *value < 128,
            Self::ChannelPressure { value } => *value < 128,
            Self::PitchBend { value } => (-8192..=8191).contains(value),
        }
    }
}

/// A track-local MIDI articulation mapping. Messages are emitted on its
/// configured zero-based channel when notes carrying this ID start or end.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExpressionMapEntry {
    pub articulation_id: u8,
    #[serde(default)]
    pub name: String,
    /// Read only when migrating early projects written by the first keyswitch editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyswitch_pitch: Option<u8>,
    #[serde(default)]
    pub channel: u8,
    /// Exclusive ExpressionMapPro direction group (0 keeps legacy ART-ID behavior).
    #[serde(default)]
    pub group: u8,
    #[serde(default)]
    pub outputs: Vec<ExpressionMapOutput>,
    /// MIDI messages sent when a note carrying this articulation ends.
    #[serde(default)]
    pub off_outputs: Vec<ExpressionMapOutput>,
    /// Messages sent when the active exclusive-group articulation changes.
    #[serde(default)]
    pub transition_off_outputs: Vec<ExpressionMapOutput>,
}

fn default_note_probability() -> u8 {
    100
}
fn default_note_repeat_count() -> u16 {
    1
}
fn note_expression_parameter_valid(parameter: NoteExpressionParameter) -> bool {
    match parameter {
        NoteExpressionParameter::Pitch
        | NoteExpressionParameter::Pressure
        | NoteExpressionParameter::Timbre => true,
        NoteExpressionParameter::Controller(controller) => controller < 128,
    }
}

fn default_midi_vibrato_rate_millihz() -> u16 {
    5_000
}

/// Persisted logical sidechain edge. Runtime audio buffers are intentionally
/// not serialized; hydration recreates the owned buffer publication from the
/// source and destination track identities.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SidechainRouteContract {
    pub source_id: u32,
    pub destination_id: u32,
    pub plugin_index: u32,
    #[serde(default = "default_sidechain_tap_point")]
    pub tap_point: u32,
}

fn default_sidechain_tap_point() -> u32 {
    2
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FeedbackRouteContract {
    pub source_id: u32,
    pub destination_id: u32,
    pub gain: f32,
}

/// An acyclic audio edge. Primary routes feed the track's output chain; sends
/// add a parallel tap to a bus. Both carry stable IDs and gain through JSON,
/// history, project hydration, and the compiled processing order.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AudioRouteContract {
    pub source_id: u32,
    pub destination_id: u32,
    pub gain: f32,
    /// Parallel auxiliary send rather than the track's primary output route.
    #[serde(default)]
    pub send: bool,
    /// Selects the source tap before its fader; only meaningful for sends.
    #[serde(default)]
    pub pre_fader: bool,
    /// Source plug-in output-bus index for multi-output aux bindings
    /// (round-16 P1-1 remainder): `0` is the plug-in's main bus — the
    /// legacy route, omitted from JSON so pre-existing documents stay
    /// byte-identical. `1..=MAX_AUX_ROUTE_BUS_INDEX` selects an extra
    /// stereo bus of the sandbox plug-in in chain slot order on the
    /// source track (protocol v15 plane `index - 1`), routed to the
    /// destination aux track instead of the source's main pair. The
    /// routing kernel's gain/send tables carry only the main pair, so
    /// a bus-indexed edge must never be hydrated through them: save
    /// merges the live binding registry into the kernel snapshot as
    /// these rows, and hydration re-registers the registry from them
    /// (see the registry note below).
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub source_bus_index: u32,
    /// Chain index of the sandbox plug-in slot on the source track
    /// whose output bus `source_bus_index` taps. Only meaningful for
    /// bus-indexed (`source_bus_index > 0`) routes, which is also the
    /// only shape save emits (ENABLE OUTPUTS binds sandbox slots
    /// only); `0` is both the default for legacy/main routes and a
    /// legitimate first-slot binding, so it is omitted from JSON
    /// exactly like the bus index. The slot identity must persist:
    /// the registry key and the staged-plane registry are both
    /// (track, chain index), and a source track may carry several
    /// sandbox slots whose buses cannot be told apart by track alone.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub source_plugin_index: u32,
}

/// Largest representable [`AudioRouteContract::source_bus_index`]:
/// mirrors the protocol's `MAX_AUX_OUTPUT_BUSES` (v15 aux planes for
/// plug-in buses 1..=4) without coupling the contract module to the
/// mailbox layout.
pub const MAX_AUX_ROUTE_BUS_INDEX: u32 = 4;

impl AudioRouteContract {
    /// Fail-closed checks for the bus-index fields: the bus index
    /// must stay within the staged aux planes, and a plug-in slot
    /// index without a bus index is unrepresentable (the kernel
    /// snapshot never emits it, so it would silently vanish on the
    /// next save). Document validation calls this per route; the
    /// registry and the graph tap re-check the same bounds at their
    /// own boundaries.
    pub fn validate(&self) -> Result<()> {
        if self.source_bus_index > MAX_AUX_ROUTE_BUS_INDEX {
            bail!(
                "audio route source bus index {} exceeds the staged aux plane count",
                self.source_bus_index
            );
        }
        if self.source_bus_index == 0 && self.source_plugin_index != 0 {
            bail!(
                "audio route source plug-in index {} requires a bus-indexed route",
                self.source_plugin_index
            );
        }
        Ok(())
    }
}

/// One live multi-output aux binding: plug-in bus `source_bus_index`
/// (1..=4) of sandbox slot `plugin_index` on `source_track_id` feeds
/// `destination_track_id` (an aux/bus track created by ENABLE
/// OUTPUTS) at `gain`. Keyed by the owning engine block state's
/// address (`engine_key`, the `EngineBlockState` pointer the graph
/// walk runs on) so bindings for one engine can never be read by
/// another engine's walk. The registry is the live-session
/// authority; the persisted form is [`AudioRouteContract`] with
/// `source_bus_index`/`source_plugin_index` set — save merges these
/// bindings into the document routes and hydration re-registers
/// them under the loading engine's block state (see the field doc).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AuxOutputBinding {
    pub engine_key: usize,
    pub source_track_id: u32,
    pub plugin_index: u32,
    pub source_bus_index: u32,
    pub destination_track_id: u32,
    pub gain: f32,
}

fn aux_output_binding_registry()
-> &'static std::sync::Mutex<std::collections::HashMap<usize, Vec<AuxOutputBinding>>> {
    static REGISTRY: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<usize, Vec<AuxOutputBinding>>>,
    > = std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Total live binding count mirrored atomically, so the audio-thread
/// graph walk can skip the registry lock entirely on the (overwhelming)
/// unbound path — the `live_midi_pending` precedent in the block host.
fn aux_output_binding_count_state() -> &'static std::sync::atomic::AtomicU32 {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    &COUNT
}

/// Number of live aux bindings across all engines (fast-path gate for
/// the graph walk and the solo-eligibility augmentation).
pub(crate) fn aux_output_binding_count() -> u32 {
    aux_output_binding_count_state().load(std::sync::atomic::Ordering::Acquire)
}

fn refresh_aux_output_binding_count(
    registry: &std::collections::HashMap<usize, Vec<AuxOutputBinding>>,
) {
    let total: usize = registry.values().map(Vec::len).sum();
    aux_output_binding_count_state()
        .store(total.min(u32::MAX as usize) as u32, std::sync::atomic::Ordering::Release);
}

/// Records one aux binding (or replaces the destination/gain of the
/// binding for the same engine/source/plugin/bus — the ENABLE
/// OUTPUTS idempotency rule). Returns false for an unrepresentable
/// binding: zero engine/track ids, a self-edge, a bus index outside
/// `1..=MAX_AUX_ROUTE_BUS_INDEX`, or a non-finite/out-of-range gain
/// (the same `0 < gain <= 2` window persisted routes use).
pub(crate) fn register_aux_output_binding(binding: AuxOutputBinding) -> bool {
    if binding.engine_key == 0
        || binding.source_track_id == 0
        || binding.destination_track_id == 0
        || binding.source_track_id == binding.destination_track_id
        || !(1..=MAX_AUX_ROUTE_BUS_INDEX).contains(&binding.source_bus_index)
        || !binding.gain.is_finite()
        || binding.gain <= 0.0
        || binding.gain > 2.0
    {
        return false;
    }
    let mut registry = aux_output_binding_registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let engine_bindings = registry.entry(binding.engine_key).or_default();
    if let Some(existing) = engine_bindings.iter_mut().find(|existing| {
        existing.source_track_id == binding.source_track_id
            && existing.plugin_index == binding.plugin_index
            && existing.source_bus_index == binding.source_bus_index
    }) {
        *existing = binding;
    } else {
        engine_bindings.push(binding);
    }
    refresh_aux_output_binding_count(&registry);
    true
}

/// Snapshot of one engine's live aux bindings (empty for an unknown
/// engine). The graph walk takes this once per block.
pub(crate) fn aux_output_bindings_for_engine(engine_key: usize) -> Vec<AuxOutputBinding> {
    aux_output_binding_registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&engine_key)
        .cloned()
        .unwrap_or_default()
}

/// Drops every binding registered under `engine_key`. Exists for
/// tests and engine teardown symmetry; production ENABLE only adds.
pub(crate) fn clear_aux_output_bindings_for_engine(engine_key: usize) {
    let mut registry = aux_output_binding_registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    registry.remove(&engine_key);
    refresh_aux_output_binding_count(&registry);
}

impl MidiNoteContract {
    pub fn validate(&self) -> Result<()> {
        if self.pitch > 127
            || self.midi_channel >= 16
            || self.velocity == 0
            || self.velocity > 127
            || self.length_samples == 0
        {
            bail!("invalid MIDI note fields");
        }
        if self.start_sample.checked_add(self.length_samples).is_none() {
            bail!("MIDI note range overflows sample position");
        }
        if self.phoneme.len() > 128 || self.phoneme.contains('\0') {
            bail!("MIDI note phoneme is invalid");
        }
        if self.lyric.len() > 1_024 || self.lyric.contains('\0') {
            bail!("MIDI note lyric is invalid");
        }
        if self.pitch_curve_cents.len() > 256 {
            bail!("MIDI note pitch curve is too large");
        }
        if !(500..=20_000).contains(&self.vibrato_rate_millihz) {
            bail!("MIDI note vibrato rate is outside the supported range");
        }
        if u64::from(self.portamento_samples) > self.length_samples {
            bail!("MIDI note portamento exceeds note length");
        }
        if self.probability > 100 || self.repeat_count == 0 {
            bail!("MIDI note probability/repeat attributes are invalid");
        }
        if self.voice > 3 {
            bail!("MIDI note voice is outside the supported range (0..=3)");
        }
        if self.hairpin > 4 {
            bail!("MIDI note hairpin role is outside the supported range (0..=4)");
        }
        if self.ottava > 8 {
            bail!("MIDI note ottava role is outside the supported range (0..=8)");
        }
        if self.ornament > 7 {
            bail!("MIDI note ornament is outside the supported range (0..=7)");
        }
        if self.tremolo > 3 {
            bail!("MIDI note tremolo count is outside the supported range (0..=3)");
        }
        if self.fingering > 5 {
            bail!("MIDI note fingering is outside the supported range (0..=5)");
        }
        if self.string_number > 6 {
            bail!("MIDI note string number is outside the supported range (0..=6)");
        }
        if self.volta > 2 {
            bail!("MIDI note volta role is outside the supported range (0..=2)");
        }
        if self.note_expression.len() > 256 {
            bail!("MIDI note expression carries too many curves");
        }
        for (index, (parameter, points)) in self.note_expression.iter().enumerate() {
            if !note_expression_parameter_valid(*parameter) {
                bail!("MIDI note expression parameter is invalid");
            }
            if self.note_expression[..index]
                .iter()
                .any(|(earlier, _)| earlier == parameter)
            {
                bail!("MIDI note expression repeats a parameter");
            }
            if points.is_empty()
                || points.len() > 1_000_000
                || points.iter().any(|point| {
                    !point.value.is_finite()
                        || !(-1.0..=1.0).contains(&point.value)
                        || point.offset_samples > self.length_samples
                })
                || !points
                    .windows(2)
                    .all(|pair| pair[0].offset_samples < pair[1].offset_samples)
            {
                bail!("MIDI note expression points are invalid");
            }
        }
        Ok(())
    }
}

/// One control point of a caller-supplied ease curve in the unit square.
/// `t` runs 0 (segment start) to 1 (segment end); `y` is the eased amount.
/// `x` values inside the unit interval keep the cubic Bézier invertible on
/// `x`, which is what the evaluator needs to map normalized time to value.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

/// The interpolation shapes an authored curve can carry. Serializes tagged
/// with `kind`; the legacy sigmoid lives in [`Curve::Shortcut`] and keeps the
/// original bare-number encoding.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Shape {
    /// A straight line from left to right value.
    Linear,
    /// Holds the left value; jumps to the right value at `amount == 1`.
    Step,
    /// Cubic Bézier ease between the segment endpoints with the two given
    /// control points (endpoints are implicitly (0, 0) and (1, 1)).
    Bezier { p: [Point; 2] },
}

/// The interpolation of one automation curve segment. Legacy projects store
/// a bare `curve` number; new shapes serialize as `{"kind": "..."}` objects,
/// so older projects round-trip byte-identically and each entity carries a
/// single, unambiguous representation.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Curve {
    /// Legacy sigmoid weight in `-1.0..=1.0`; `0.0` is a straight line.
    Shortcut(f32),
    /// Explicit shapes added by the curve unification.
    Shaped(Shape),
}

impl Default for Curve {
    fn default() -> Self {
        Self::Shortcut(0.0)
    }
}

impl Curve {
    /// True when the shape is finite and within its valid parameter range.
    pub fn is_valid(self) -> bool {
        match self {
            Curve::Shortcut(weight) => weight.is_finite() && (-1.0..=1.0).contains(&weight),
            Curve::Shaped(Shape::Linear) | Curve::Shaped(Shape::Step) => true,
            Curve::Shaped(Shape::Bezier { p }) => {
                let [first, second] = p;
                [first, second].into_iter().all(|point| {
                    point.x.is_finite()
                        && point.y.is_finite()
                        && (0.0..=1.0).contains(&point.x)
                        && (0.0..=1.0).contains(&point.y)
                }) && first.x <= second.x
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AutomationPointContract {
    pub time: f64,
    pub value: f32,
    #[serde(default)]
    pub curve: Curve,
}

/// Canonicalizes a contract lane to the exact form the native lane
/// stores after load (see `pack_lane_triples`): Shortcut segments
/// pass through, Linear becomes shortcut weight 0, and Step/Bezier
/// segments bake to linear sub-points. Applying this when a
/// document is loaded (and when built from the engine layout) makes
/// save -> load -> save byte-stable for shaped lanes: the first
/// save after a load already carries the baked form the engine
/// will snapshot back.
pub fn canonicalize_automation_lane(points: &mut Vec<AutomationPointContract>) {
    if points.is_empty() {
        return;
    }
    let triples: Vec<(f64, f64, Curve)> = points
        .iter()
        .map(|point| (point.time, f64::from(point.value), point.curve.clone()))
        .collect();
    let packed = crate::automation::curve_eval::pack_lane_triples(&triples);
    *points = packed
        .chunks_exact(3)
        .map(|chunk| AutomationPointContract {
            time: chunk[0],
            value: chunk[1] as f32,
            curve: Curve::Shortcut(chunk[2] as f32),
        })
        .collect();
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TempoEventContract {
    pub beat: f64,
    pub bpm: f64,
    #[serde(default)]
    pub ramp: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TimeSignatureEventContract {
    pub beat: f64,
    pub numerator: u8,
    pub denominator: u8,
}

impl TimeSignatureEventContract {
    pub fn validate(&self) -> Result<()> {
        if !self.beat.is_finite()
            || self.beat < 0.0
            || !(1..=32).contains(&self.numerator)
            || !matches!(self.denominator, 1 | 2 | 4 | 8 | 16 | 32)
        {
            bail!("invalid time signature event");
        }
        Ok(())
    }
}
