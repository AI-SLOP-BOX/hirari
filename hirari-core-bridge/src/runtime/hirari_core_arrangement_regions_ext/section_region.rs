use super::*;include!("set_region_name.rs");
include!("quantize_region_audio_note_pitch_diagnostic_json.rs");
include!("flatten_region_audio_note_formant_diagnostic_json.rs");
include!("trim_region_audio_note_segment.rs");
include!("duplicate_region_audio_note_selected_segments.rs");
include!("split_region_audio_note_selected_segments_diagnostic_json.rs");


// ---------------------------------------------------------------------------
// Arranger sections (engine-level time-range operations)
//
// An arranger section is a time range applied to every track at once. The
// contract is the commercial one: only regions FULLY inside the range may
// participate, sync groups move as one unit (any member inside the range
// requires every member fully inside), and locked regions refuse the whole
// operation atomically - a section edit either lands whole or changes
// nothing. MIDI note contracts are re-parented alongside their regions.
// ---------------------------------------------------------------------------

/// One region's section-relevant geometry, parsed from the live layout.
#[derive(Clone, Copy, Debug)]
pub(super) struct SectionRegion {
    track_id: u32,
    region_id: u32,
    start_sample: u64,
    len: u64,
    sync_group: u32,
    locked: bool,
}

pub(super) fn section_regions(core: &HirariCore) -> Option<Vec<SectionRegion>> {
    let layout: serde_json::Value = serde_json::from_str(&core.get_project_layout_json()).ok()?;
    let tracks = layout.as_array()?;
    let mut regions = Vec::new();
    for track in tracks {
        let Some(track_id) = track
            .get("id")
            .and_then(serde_json::Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
        else {
            continue;
        };
        let Some(list) = track.get("regions").and_then(serde_json::Value::as_array) else {
            continue;
        };
        for region in list {
            let Some(region_id) = region
                .get("id")
                .and_then(serde_json::Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
            else {
                continue;
            };
            let Some(start_sample) = region.get("start").and_then(serde_json::Value::as_u64) else {
                continue;
            };
            let Some(len) = region.get("len").and_then(serde_json::Value::as_u64) else {
                continue;
            };
            regions.push(SectionRegion {
                track_id,
                region_id,
                start_sample,
                len,
                sync_group: region
                    .get("sync_group")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|value| u32::try_from(value).ok())
                    .unwrap_or(0),
                locked: region
                    .get("locked")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
            });
        }
    }
    Some(regions)
}

/// Regions that the section edit would touch: every region fully inside the
/// range, plus - for any sync-grouped participant - the whole group, which
/// must also sit fully inside. A crossing region or a locked participant
/// refuses the whole section (None).
pub(super) fn section_participants(
    regions: &[SectionRegion],
    start_sample: u64,
    end_sample: u64,
) -> Option<Vec<SectionRegion>> {
    if end_sample <= start_sample {
        return None;
    }
    let mut picked = Vec::new();
    let mut groups = std::collections::BTreeSet::new();
    for region in regions {
        let region_end = region.start_sample.checked_add(region.len)?;
        if region.start_sample >= end_sample || region_end <= start_sample {
            continue;
        }
        if region.start_sample < start_sample || region_end > end_sample || region.locked {
            return None;
        }
        picked.push(*region);
        if region.sync_group != 0 {
            groups.insert(region.sync_group);
        }
    }
    if regions.iter().any(|region| {
        groups.contains(&region.sync_group)
            && !picked.iter().any(|picked| {
                picked.track_id == region.track_id && picked.region_id == region.region_id
            })
    }) {
        return None;
    }
    if picked.is_empty() {
        return None;
    }
    picked.sort_by_key(|r| (r.track_id, r.start_sample, r.region_id));
    picked.dedup_by(|a, b| a.track_id == b.track_id && a.region_id == b.region_id);
    Some(picked)
}

impl HirariCore {
    /// Moves a whole arrangement section by `delta_beats`. Atomic: any region
    /// crossing the section edge, any locked region, or a sync group split by
    /// the range refuses the edit without touching anything.
    pub fn arranger_section_move(&self, start_beat: f64, end_beat: f64, delta_beats: f64) -> bool {
        if !start_beat.is_finite()
            || !end_beat.is_finite()
            || !delta_beats.is_finite()
            || delta_beats == 0.0
            || end_beat <= start_beat
        {
            return false;
        }
        let start_sample = self.beats_to_samples(start_beat.max(0.0));
        let end_sample = self.beats_to_samples(end_beat.max(0.0));
        let target_beat = start_beat.max(0.0) + delta_beats;
        if !target_beat.is_finite() || target_beat < 0.0 {
            return false;
        }
        let delta = i128::from(self.beats_to_samples(target_beat)) - i128::from(start_sample);
        if delta == 0 {
            return false;
        }
        let Some(regions) = section_regions(self) else {
            return false;
        };
        let Some(participants) = section_participants(&regions, start_sample, end_sample) else {
            return false;
        };
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        // Pre-check every destination for overflow before any write.
        let mut moves = Vec::with_capacity(participants.len());
        for region in &participants {
            let Some(target) = shifted_sample(region.start_sample, delta) else {
                return false;
            };
            moves.push((region.track_id, region.region_id, target));
        }
        if engine.is_undo_transaction_active() {
            return false;
        }
        self.begin_undo_transaction("Arrange Section Move");
        if !engine.is_undo_transaction_active() {
            return false;
        }
        for (tid, rid, target) in moves {
            if !self.move_region_to_sample(tid, rid, target) {
                let _ = self.abort_undo_transaction();
                return false;
            }
        }
        // Sync-grouped participants: keep note contracts with their regions.
        if !self.reparent_notes_after_section_move(&participants, delta) {
            let _ = self.abort_undo_transaction();
            return false;
        }
        if !self.end_undo_transaction() {
            let _ = self.abort_undo_transaction();
            return false;
        }
        true
    }

    /// Re-parents MIDI notes of section-moved regions by the same delta.
    fn reparent_notes_after_section_move(
        &self,
        participants: &[SectionRegion],
        delta: i128,
    ) -> bool {
        let touched: std::collections::HashSet<(u32, u32)> = participants
            .iter()
            .map(|r| (r.track_id, r.region_id))
            .collect();
        let mut notes = match self.scheduled_midi_notes.lock() {
            Ok(notes) => notes.clone(),
            Err(_) => return false,
        };
        let mut changed = false;
        for note in &mut notes {
            if touched.contains(&(note.track_id, note.region_id)) {
                let Some(next) = shifted_sample(note.start_sample, delta) else {
                    return false;
                };
                note.start_sample = next;
                if note.validate().is_err() {
                    return false;
                }
                changed = true;
            }
        }
        !changed || self.replace_midi_note_contracts(notes, true)
    }

    /// Deletes a whole arrangement section. Same atomicity contract as the
    /// section move.
    pub fn arranger_section_delete(&self, start_beat: f64, end_beat: f64) -> bool {
        if !start_beat.is_finite() || !end_beat.is_finite() || end_beat <= start_beat {
            return false;
        }
        let start_sample = self.beats_to_samples(start_beat.max(0.0));
        let end_sample = self.beats_to_samples(end_beat.max(0.0));
        let Some(regions) = section_regions(self) else {
            return false;
        };
        let Some(participants) = section_participants(&regions, start_sample, end_sample) else {
            return false;
        };
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        if engine.is_undo_transaction_active() {
            return false;
        }
        self.begin_undo_transaction("Arrange Section Delete");
        if !engine.is_undo_transaction_active() {
            return false;
        }
        for region in &participants {
            if !self.remove_region(region.track_id, region.region_id) {
                let _ = self.abort_undo_transaction();
                return false;
            }
        }
        if !self.end_undo_transaction() {
            let _ = self.abort_undo_transaction();
            return false;
        }
        true
    }

    /// Repeats a whole arrangement section: `copies - 1` copies are placed
    /// immediately after the source range, each shifted by the range length.
    /// Returns the number of copies written (0 = refused).
    pub fn arranger_section_repeat(&self, start_beat: f64, end_beat: f64, copies: u32) -> usize {
        if !start_beat.is_finite()
            || !end_beat.is_finite()
            || end_beat <= start_beat
            || copies < 2
            || copies > 64
        {
            return 0;
        }
        let start_sample = self.beats_to_samples(start_beat.max(0.0));
        let end_sample = self.beats_to_samples(end_beat.max(0.0));
        let Some(regions) = section_regions(self) else {
            return 0;
        };
        let Some(participants) = section_participants(&regions, start_sample, end_sample) else {
            return 0;
        };
        let Some(engine) = self.engine_opt() else {
            return 0;
        };
        let range = end_sample - start_sample;
        if engine.is_undo_transaction_active() {
            return 0;
        }
        self.begin_undo_transaction("Arrange Section Repeat");
        if !engine.is_undo_transaction_active() {
            return 0;
        }
        let mut written = 0usize;
        for copy in 1..copies {
            let offset = match shifted_sample(0, i128::from(range) * i128::from(copy)) {
                Some(offset) if offset > 0 => offset,
                _ => {
                    let _ = self.abort_undo_transaction();
                    return 0;
                }
            };
            for region in &participants {
                let Some(target) = shifted_sample(region.start_sample, i128::from(offset)) else {
                    let _ = self.abort_undo_transaction();
                    return 0;
                };
                // duplicate_region has its own transaction guard; nesting
                // keeps everything in one undo entry.
                let target_beat = self.samples_to_beats(target);
                if self.duplicate_region(region.track_id, region.region_id, target_beat) == 0 {
                    let _ = self.abort_undo_transaction();
                    return 0;
                }
                written += 1;
            }
        }
        if !self.end_undo_transaction() {
            let _ = self.abort_undo_transaction();
            return 0;
        }
        written
    }
}include!("arranger_section_copy.rs");
include!("run_region_process.rs");


/// What one process run should apply: a single fixed op (the sample-editor
/// buttons) or the region's persisted enabled processing-history chain.
enum RegionProcessPlan {
    Fixed {
        ops: Vec<RegionProcessOp>,
        undo_label: &'static str,
        file_name: &'static str,
    },
    FromHistory,
    /// Render the enabled chain into the preview sampler without
    /// touching the region or its undo history (DOP audition).
    PreviewFromHistory,
    /// Render the unprocessed source into the preview sampler (A/B dry).
    DryPreview,
}

/// One destructive sample-editor process op; see
/// `process_region_audio_impl` for the shared span/swap/refusal
/// semantics. `Normalize` covers both the legacy 0 dBFS op
/// (`target_dbfs: 0.0`) and normalize-to-target.
#[derive(Clone, Copy)]
enum RegionProcessOp {
    Normalize {
        target_dbfs: f64,
    },
    RemoveDc,
    Gain {
        db: f64,
    },
    Silence,
    Reverse,
    PitchShift {
        semitones: f64,
        preserve_formant: bool,
    },
    FormantShift {
        semitones: f64,
    },
    FadeIn {
        seconds: f64,
    },
    FadeOut {
        seconds: f64,
    },
    InvertPhase,
    SwapChannels,
    TimeStretch {
        ratio: f32,
    },
    MonoSum,
    StereoWidth {
        width: f32,
    },
    HighPass {
        cutoff_hz: f32,
    },
    LowPass {
        cutoff_hz: f32,
    },
    NormalizeLoudness {
        target_lufs: f32,
    },
}

impl RegionProcessOp {
    /// Maps one persisted processing-history step (`operation` name and
    /// `parameter`) to its audio op; unknown names return `None`.
    fn from_processing_step(operation: &str, parameter: f32) -> Option<RegionProcessOp> {
        let name = operation.trim().to_ascii_lowercase();
        let op = match name.as_str() {
            "gain" | "gain_db" | "region_gain" => RegionProcessOp::Gain {
                db: f64::from(parameter),
            },
            "normalize" | "normalize_peak" | "normalize_peak_to" => RegionProcessOp::Normalize {
                target_dbfs: f64::from(parameter),
            },
            "remove_dc" | "dc" | "dc_offset" => RegionProcessOp::RemoveDc,
            "silence" => RegionProcessOp::Silence,
            "reverse" => RegionProcessOp::Reverse,
            "pitch_shift" | "pitchshift" | "pitch-shift" | "pitch" => RegionProcessOp::PitchShift {
                semitones: f64::from(parameter),
                preserve_formant: false,
            },
            "pitch_shift_formant"
            | "pitch_shift_preserve_formant"
            | "pitch_preserve_formant"
            | "formant_pitch_shift" => RegionProcessOp::PitchShift {
                semitones: f64::from(parameter),
                preserve_formant: true,
            },
            "formant_shift" | "formantshift" | "formant-shift" | "formant" => {
                RegionProcessOp::FormantShift {
                    semitones: f64::from(parameter),
                }
            }
            "fade_in" | "fadein" | "fade-in" => RegionProcessOp::FadeIn {
                seconds: f64::from(parameter),
            },
            "fade_out" | "fadeout" | "fade-out" => RegionProcessOp::FadeOut {
                seconds: f64::from(parameter),
            },
            "invert_phase" | "invert-phase" | "phase_invert" | "invert_polarity"
            | "polarity_invert" => RegionProcessOp::InvertPhase,
            "swap_channels" | "swap-channels" | "swap_lr" | "stereo_flip" => {
                RegionProcessOp::SwapChannels
            }
            "time_stretch" | "timestretch" | "time-stretch" | "stretch" => {
                RegionProcessOp::TimeStretch { ratio: parameter }
            }
            "mono" | "mono_sum" | "monosum" | "downmix_mono" => RegionProcessOp::MonoSum,
            "stereo_width" | "stereowidth" | "stereo-width" | "width" => {
                RegionProcessOp::StereoWidth { width: parameter }
            }
            "high_pass" | "highpass" | "hpf" => RegionProcessOp::HighPass {
                cutoff_hz: parameter,
            },
            "low_pass" | "lowpass" | "lpf" => RegionProcessOp::LowPass {
                cutoff_hz: parameter,
            },
            "normalize_loudness" | "normalize_lufs" | "loudness_normalize" | "lufs" => {
                RegionProcessOp::NormalizeLoudness {
                    target_lufs: parameter,
                }
            }
            _ => return None,
        };
        Some(op)
    }

    /// Param bounds, refused before any region access: gain must be
    /// finite with |dB| <= 48 (reject, not clamp — house style is to
    /// refuse absurd values with feedback); normalize targets must be
    /// finite and <= 0 dBFS.
    fn validate(&self) -> Result<(), &'static str> {
        match *self {
            RegionProcessOp::Gain { db } if !db.is_finite() || db.abs() > 48.0 => {
                Err("invalid_gain_db")
            }
            RegionProcessOp::Normalize { target_dbfs }
                if !target_dbfs.is_finite() || target_dbfs > 0.0 =>
            {
                Err("invalid_target_dbfs")
            }
            RegionProcessOp::PitchShift { semitones, .. }
                if !semitones.is_finite() || semitones.abs() > 24.0 =>
            {
                Err("invalid_pitch_semitones")
            }
            RegionProcessOp::FormantShift { semitones }
                if !semitones.is_finite() || semitones.abs() > 24.0 =>
            {
                Err("invalid_formant_semitones")
            }
            RegionProcessOp::FadeIn { seconds } | RegionProcessOp::FadeOut { seconds }
                if !seconds.is_finite() || !(0.0..=10.0).contains(&seconds) =>
            {
                Err("invalid_fade_seconds")
            }
            RegionProcessOp::TimeStretch { ratio }
                if !ratio.is_finite() || !(0.25..=4.0).contains(&ratio) =>
            {
                Err("invalid_time_stretch_ratio")
            }
            RegionProcessOp::StereoWidth { width }
                if !width.is_finite() || !(0.0..=2.0).contains(&width) =>
            {
                Err("invalid_stereo_width")
            }
            RegionProcessOp::NormalizeLoudness { target_lufs }
                if !target_lufs.is_finite() || !(-40.0..=0.0).contains(&target_lufs) =>
            {
                Err("invalid_lufs_target")
            }
            RegionProcessOp::HighPass { cutoff_hz } | RegionProcessOp::LowPass { cutoff_hz }
                if !cutoff_hz.is_finite() || !(20.0..=20_000.0).contains(&cutoff_hz) =>
            {
                Err("invalid_filter_cutoff")
            }
            _ => Ok(()),
        }
    }

    fn file_name(&self) -> &'static str {
        match *self {
            RegionProcessOp::Normalize { target_dbfs } if target_dbfs == 0.0 => "normalize",
            RegionProcessOp::Normalize { .. } => "normalize-to",
            RegionProcessOp::RemoveDc => "remove-dc",
            RegionProcessOp::Gain { .. } => "gain",
            RegionProcessOp::Silence => "silence",
            RegionProcessOp::Reverse => "reverse",
            RegionProcessOp::PitchShift {
                preserve_formant: true,
                ..
            } => "pitch-shift-formant",
            RegionProcessOp::PitchShift { .. } => "pitch-shift",
            RegionProcessOp::FormantShift { .. } => "formant-shift",
            RegionProcessOp::FadeIn { .. } => "fade-in",
            RegionProcessOp::FadeOut { .. } => "fade-out",
            RegionProcessOp::InvertPhase => "invert-phase",
            RegionProcessOp::SwapChannels => "swap-channels",
            RegionProcessOp::TimeStretch { .. } => "time-stretch",
            RegionProcessOp::MonoSum => "mono-sum",
            RegionProcessOp::StereoWidth { .. } => "stereo-width",
            RegionProcessOp::NormalizeLoudness { .. } => "normalize-loudness",
            RegionProcessOp::HighPass { .. } => "high-pass",
            RegionProcessOp::LowPass { .. } => "low-pass",
        }
    }

    fn undo_label(&self) -> &'static str {
        match *self {
            RegionProcessOp::Normalize { target_dbfs } if target_dbfs == 0.0 => {
                "Normalize Region Peak"
            }
            RegionProcessOp::Normalize { .. } => "Normalize Region Peak To",
            RegionProcessOp::RemoveDc => "Remove Region DC",
            RegionProcessOp::Gain { .. } => "Apply Region Gain",
            RegionProcessOp::Silence => "Silence Region",
            RegionProcessOp::Reverse => "Reverse Region",
            RegionProcessOp::PitchShift {
                preserve_formant: true,
                ..
            } => "Formant-Preserving Pitch Shift Region",
            RegionProcessOp::PitchShift { .. } => "Pitch Shift Region",
            RegionProcessOp::FormantShift { .. } => "Formant Shift Region",
            RegionProcessOp::FadeIn { .. } => "Fade In Region",
            RegionProcessOp::FadeOut { .. } => "Fade Out Region",
            RegionProcessOp::InvertPhase => "Invert Region Phase",
            RegionProcessOp::SwapChannels => "Swap Region Channels",
            RegionProcessOp::TimeStretch { .. } => "Time Stretch Region",
            RegionProcessOp::MonoSum => "Mono Sum Region",
            RegionProcessOp::StereoWidth { .. } => "Stereo Width Region",
            RegionProcessOp::NormalizeLoudness { .. } => "Normalize Region Loudness",
            RegionProcessOp::HighPass { .. } => "High-Pass Region",
            RegionProcessOp::LowPass { .. } => "Low-Pass Region",
        }
    }
}

/// Outcome of a successful process op; see `process_region_audio_impl`.
struct RegionProcessOutcome {
    peak_before: f32,
    gain_applied: f32,
    dc_removed: Vec<f64>,
    changed: bool,
    applied: usize,
}

/// Offline spectral pitch shift of interleaved audio through the
/// Signalsmith stretch kernel (pitch-only transpose, formant compensation
/// off, length preserved): the target receives the same timeline length,
/// and the kernel's analysis/synthesis latency is primed with silence so
/// output sample 0 lines up with input sample 0. Silent input is left
/// untouched by the caller; a kernel setup failure refuses the op before
/// anything is written.
fn pitch_shift_interleaved(
    interleaved: &mut [f32],
    channels: usize,
    span: usize,
    sample_rate: f64,
    semitones: f32,
    preserve_formant: bool,
) -> Result<(), &'static str> {
    spectral_stretch_interleaved(
        interleaved,
        channels,
        span,
        sample_rate,
        semitones,
        0.0,
        preserve_formant,
    )
}

/// Offline formant shift (no transposition): moves the spectral envelope
/// while the fundamental stays in place, same length and latency
/// alignment as the pitch shift.
fn formant_shift_interleaved(
    interleaved: &mut [f32],
    channels: usize,
    span: usize,
    sample_rate: f64,
    semitones: f32,
) -> Result<(), &'static str> {
    spectral_stretch_interleaved(
        interleaved,
        channels,
        span,
        sample_rate,
        0.0,
        semitones,
        false,
    )
}

fn spectral_stretch_interleaved(
    interleaved: &mut [f32],
    channels: usize,
    span: usize,
    sample_rate: f64,
    transpose_semitones: f32,
    formant_semitones: f32,
    formant_compensation: bool,
) -> Result<(), &'static str> {
    if channels == 0 || span == 0 {
        return Ok(());
    }
    if interleaved.len() != span * channels {
        return Err("pitch_shift_failed");
    }
    let mut kernel = crate::signalsmith_stretch::SignalsmithStretch::new();
    kernel.preset_default(channels, sample_rate as f32, true);
    kernel.set_transpose_semitones(transpose_semitones, 0.0);
    kernel.set_formant_semitones(formant_semitones, formant_compensation);
    // The kernel delays its output by input_latency + output_latency
    // samples: prepend that much silence, then write each output sample
    // back latency_pad earlier so the result lines up with the input.
    let latency_pad = (kernel.input_latency().max(0) + kernel.output_latency().max(0)) as usize;
    let chunk = 64usize;
    let total = latency_pad.checked_add(span).ok_or("pitch_shift_failed")?;
    let mut inputs: Vec<Vec<f32>> = vec![vec![0.0f32; chunk * 4 + 2]; channels];
    let mut outputs: Vec<Vec<f32>> = vec![vec![0.0f32; chunk]; channels];
    let mut offset = 0usize;
    while offset < total {
        let frames = (total - offset).min(chunk);
        for (channel, buffer) in inputs.iter_mut().enumerate() {
            for (index, sample) in buffer[..frames].iter_mut().enumerate() {
                let global = offset + index;
                *sample = if global < span {
                    interleaved[global * channels + channel]
                } else {
                    0.0
                };
            }
        }
        for buffer in &mut outputs {
            for sample in &mut buffer[..frames] {
                *sample = 0.0;
            }
        }
        {
            let input_slices: Vec<&[f32]> = inputs.iter().map(|b| &b[..frames]).collect();
            let mut output_slices: Vec<&mut [f32]> =
                outputs.iter_mut().map(|b| &mut b[..frames]).collect();
            kernel.process(&input_slices, frames, &mut output_slices, frames);
        }
        for (channel, buffer) in outputs.iter().enumerate() {
            for (index, sample) in buffer[..frames].iter().enumerate() {
                let global = offset + index;
                if global >= latency_pad {
                    let target = global - latency_pad;
                    if target < span {
                        interleaved[target * channels + channel] =
                            if sample.is_finite() { *sample } else { 0.0 };
                    }
                }
            }
        }
        offset += frames;
    }
    Ok(())
}

/// Offline time stretch through the Signalsmith stretch kernel: the
/// interleaved span is resampled in time by `ratio` (>1 longer/slower,
/// <1 shorter/faster) preserving pitch, and the buffer is replaced by
/// the stretched span. The kernel delays its output by input_latency +
/// output_latency samples: the matching input pre-roll and output pad
/// are derived from the ratio so output sample 0 lines up with input
/// sample 0, and the streamed chunks keep the kernel continuous.
fn time_stretch_interleaved(
    interleaved: &mut Vec<f32>,
    channels: usize,
    span: usize,
    sample_rate: f64,
    ratio: f32,
) -> Result<(), &'static str> {
    if channels == 0 || span == 0 {
        return Ok(());
    }
    if interleaved.len() != span * channels {
        return Err("time_stretch_failed");
    }
    if !ratio.is_finite() || !(0.25..=4.0).contains(&ratio) {
        return Err("invalid_time_stretch_ratio");
    }
    if (ratio - 1.0).abs() < 1.0e-6 {
        return Ok(());
    }
    let target = (span as f64 * f64::from(ratio)).round();
    if !target.is_finite() || target < 2.0 || target > 64_000_000.0 {
        return Err("time_stretch_failed");
    }
    let target = target as usize;
    let mut kernel = crate::signalsmith_stretch::SignalsmithStretch::new();
    kernel.preset_default(channels, sample_rate as f32, true);
    let input_latency = kernel.input_latency().max(0) as f64;
    let output_latency = kernel.output_latency().max(0) as f64;
    let latency_pad = (input_latency * f64::from(ratio) + output_latency).round() as usize;
    let tail_input = ((latency_pad as f64) * span as f64 / target as f64).round() as usize;
    let total_output = latency_pad.checked_add(target).ok_or("time_stretch_failed")?;
    let total_input = tail_input.checked_add(span).ok_or("time_stretch_failed")?;
    let input_at = |virtual_index: usize| -> usize {
        ((virtual_index as u128 * total_input as u128) / total_output as u128) as usize
    };
    let chunk = 64usize;
    let mut inputs: Vec<Vec<f32>> = vec![vec![0.0f32; chunk * 4 + 2]; channels];
    let mut outputs: Vec<Vec<f32>> = vec![vec![0.0f32; chunk]; channels];
    let mut stretched = vec![0.0f32; target * channels];
    let mut offset = 0usize;
    while offset < total_output {
        let frames = (total_output - offset).min(chunk);
        let input_start = input_at(offset);
        let input_end = input_at(offset + frames);
        let input_count = input_end.saturating_sub(input_start);
        if input_count == 0 {
            return Err("time_stretch_failed");
        }
        for (channel, buffer) in inputs.iter_mut().enumerate() {
            for (index, sample) in buffer[..input_count].iter_mut().enumerate() {
                let source = input_start + index;
                *sample = if source < span {
                    interleaved[source * channels + channel]
                } else {
                    0.0
                };
            }
        }
        for buffer in &mut outputs {
            for sample in &mut buffer[..frames] {
                *sample = 0.0;
            }
        }
        {
            let input_slices: Vec<&[f32]> = inputs.iter().map(|b| &b[..input_count]).collect();
            let mut output_slices: Vec<&mut [f32]> =
                outputs.iter_mut().map(|b| &mut b[..frames]).collect();
            kernel.process(&input_slices, input_count, &mut output_slices, frames);
        }
        for (channel, buffer) in outputs.iter().enumerate() {
            for (index, sample) in buffer[..frames].iter().enumerate() {
                let global = offset + index;
                if global >= latency_pad {
                    let out_index = global - latency_pad;
                    if out_index < target {
                        stretched[out_index * channels + channel] =
                            if sample.is_finite() { *sample } else { 0.0 };
                    }
                }
            }
        }
        offset += frames;
    }
    *interleaved = stretched;
    Ok(())
}

include!("region_process_stereo_ops.rs");
include!("region_process_filter_ops.rs");
include!("processing_step_parameter.rs");

#[cfg(test)]
mod region_process_tests {
    include!("write_process_fixture_wav.rs");
    include!("processing_chain_pitch_shift_moves_a_sine_by_octaves.rs");
    include!("processing_chain_time_stretch_resizes_region.rs");
    include!("processing_chain_mono_and_stereo_width.rs");
    include!("processing_step_parameter_adjust.rs");
    include!("processing_chain_normalize_loudness.rs");
    include!("processing_chain_highpass_lowpass.rs");
}
