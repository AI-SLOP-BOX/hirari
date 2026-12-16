use crate::tempo::TempoOrchestrator;

/// Sample clock used by the engine control plane.
///
/// This is the Rust replacement for the unused C++ `EngineClock`. Playhead
/// advancement preserves its sample-rate ratio behavior; project beat
/// conversions use the same tempo-map implementation as the Rust engine.
pub struct EngineClockOrchestrator {
    quantum_playhead: f64,
    nominal_rate: f64,
    effective_rate: f64,
    tempo: TempoOrchestrator,
}

impl Default for EngineClockOrchestrator {
    fn default() -> Self {
        Self::new()
    }
}

impl EngineClockOrchestrator {
    pub fn new() -> Self {
        Self {
            quantum_playhead: 0.0,
            nominal_rate: 48_000.0,
            effective_rate: 48_000.0,
            tempo: TempoOrchestrator::new(),
        }
    }

    /// Advances the playhead by the effective-to-nominal hardware-rate ratio.
    pub fn advance(&mut self, samples: u64) {
        if !crate::dsp_limits::is_supported_sample_rate(self.nominal_rate)
            || !self.effective_rate.is_finite()
            || self.effective_rate < 0.0
        {
            return;
        }
        self.quantum_playhead += samples as f64 * (self.effective_rate / self.nominal_rate);
    }

    pub fn get_sub_sample_offset(&self) -> f64 {
        self.quantum_playhead - self.quantum_playhead.floor()
    }

    pub fn set_playhead(&mut self, beats: f64) {
        if beats.is_finite() {
            self.quantum_playhead = beats;
        }
    }

    pub fn get_current_beats(&self) -> f64 {
        self.quantum_playhead
    }

    pub fn get_current_sample(&self) -> u64 {
        self.quantum_playhead.floor().max(0.0) as u64
    }

    pub fn set_hardware_rate(&mut self, sample_rate: f64) {
        // The shared supported-rate range (dsp_limits, 8_000..=384_000 Hz),
        // not merely any positive rate: the tempo map and the rest of the
        // transport refuse rates outside it.
        if !crate::dsp_limits::is_supported_sample_rate(sample_rate) {
            return;
        }
        self.nominal_rate = sample_rate;
        if self.effective_rate == 0.0 {
            self.effective_rate = sample_rate;
        }
    }

    pub fn set_effective_rate(&mut self, sample_rate: f64) {
        if sample_rate.is_finite() && sample_rate >= 0.0 {
            self.effective_rate = sample_rate;
        }
    }

    pub fn samples_to_beats(&self, samples: u64) -> f64 {
        self.tempo.samples_to_beats(samples, self.nominal_rate)
    }

    pub fn beats_to_samples(&self, beats: f64) -> u64 {
        self.tempo.beats_to_samples(beats, self.nominal_rate)
    }

    pub fn get_musical_time(&self, samples: u64) -> MusicalTime {
        let beats = self.samples_to_beats(samples);
        let total_ticks = (beats * MusicalTime::TICKS_PER_BEAT as f64)
            .floor()
            .clamp(0.0, i64::MAX as f64) as i64;
        let ticks_per_bar = MusicalTime::TICKS_PER_BEAT * MusicalTime::BEATS_PER_BAR;
        let ticks_per_sixteenth = MusicalTime::TICKS_PER_BEAT / MusicalTime::SIXTEENTHS_PER_BEAT;
        MusicalTime {
            bar: (total_ticks / ticks_per_bar + 1).min(i32::MAX as i64) as i32,
            beat: ((total_ticks % ticks_per_bar) / MusicalTime::TICKS_PER_BEAT + 1) as i32,
            sixteenth: ((total_ticks % MusicalTime::TICKS_PER_BEAT) / ticks_per_sixteenth + 1)
                as i32,
            tick: (total_ticks % ticks_per_sixteenth) as i32,
            total_ticks,
            total_beats: beats,
        }
    }

    pub fn tempo_map_mut(&mut self) -> &mut TempoOrchestrator {
        &mut self.tempo
    }

    pub fn audit_engine_clock(&self) -> bool {
        self.quantum_playhead.is_finite()
            && self.quantum_playhead >= 0.0
            && crate::dsp_limits::is_supported_sample_rate(self.nominal_rate)
            && self.effective_rate.is_finite()
            && self.effective_rate >= 0.0
    }
}

/// Bounded engine block size used when a hardware callback is larger.
pub const ENGINE_BLOCK_SIZE: u32 = 4096;
/// Set in the upper half of the plan when the playhead sits on the cycle end
/// and must restart at the cycle start before any audio is processed.
pub const CHUNK_RESTART_PLAYHEAD: u64 = 1 << 32;

/// Chooses the next engine chunk for a hardware callback.
///
/// The low 32 bits hold the frames to process. A playhead that already reached
/// the cycle end reports [`CHUNK_RESTART_PLAYHEAD`] so the caller rewinds and
/// retries; a chunk straddling the cycle end stops at the boundary so notes,
/// automation and click timing never observe a playhead past the loop.
#[no_mangle]
pub extern "C" fn hirari_engine_chunk_plan(
    remaining: u32,
    playing: bool,
    loop_enabled: bool,
    cycle_start: u64,
    cycle_end: u64,
    playhead: u64,
) -> u64 {
    let mut chunk = ENGINE_BLOCK_SIZE.min(remaining);
    if playing && loop_enabled && cycle_end > cycle_start {
        if playhead >= cycle_end {
            return CHUNK_RESTART_PLAYHEAD;
        }
        let until_cycle_end = cycle_end - playhead;
        if until_cycle_end < u64::from(chunk) {
            chunk = until_cycle_end as u32;
        }
    }
    u64::from(chunk)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MusicalTime {
    pub bar: i32,
    pub beat: i32,
    pub sixteenth: i32,
    pub tick: i32,
    pub total_ticks: i64,
    pub total_beats: f64,
}

impl MusicalTime {
    pub const TICKS_PER_BEAT: i64 = 960;
    pub const BEATS_PER_BAR: i64 = 4;
    pub const SIXTEENTHS_PER_BEAT: i64 = 4;
}

#[cfg(test)]
mod tests {
    use super::{EngineClockOrchestrator, MusicalTime};

    #[test]
    fn advances_with_effective_rate_and_keeps_fractional_position() {
        let mut clock = EngineClockOrchestrator::new();
        clock.set_effective_rate(48_024.0);
        clock.advance(48_000);
        assert!((clock.get_current_beats() - 48_024.0).abs() < 1.0e-9);
        assert_eq!(clock.get_current_sample(), 48_024);
        assert_eq!(clock.get_sub_sample_offset(), 0.0);
        clock.set_playhead(12.75);
        assert_eq!(clock.get_sub_sample_offset(), 0.75);
    }

    #[test]
    fn hardware_rate_gates_follow_the_shared_sample_rate_range() {
        // dsp_limits' 8_000..=384_000 Hz range is what the other transport
        // modules gate on; the engine clock used to accept any positive
        // hardware rate, so a rate the tempo map refuses still became the
        // nominal beat-conversion rate.
        let mut clock = EngineClockOrchestrator::new();
        for rejected in [0.0, -1.0, 1.0, 7_999.0, 384_001.0, f64::NAN, f64::INFINITY] {
            clock.set_hardware_rate(rejected);
            assert_eq!(
                clock.samples_to_beats(48_000),
                2.0,
                "rate {rejected:?} must leave the 48 kHz nominal rate in place"
            );
            assert!(clock.audit_engine_clock(), "rate {rejected:?}");
        }
        for accepted in [8_000.0, 44_100.0, 384_000.0] {
            clock.set_hardware_rate(accepted);
            assert_eq!(
                clock.samples_to_beats(accepted as u64),
                2.0,
                "rate {accepted} must be adopted and audit"
            );
            assert!(clock.audit_engine_clock(), "rate {accepted}");
        }
    }

    #[test]
    fn invalid_rate_updates_are_ignored_and_playhead_stays_finite() {
        let mut clock = EngineClockOrchestrator::new();
        clock.set_hardware_rate(f64::NAN);
        clock.set_effective_rate(f64::INFINITY);
        clock.advance(128);
        assert_eq!(clock.get_current_beats(), 128.0);
        assert!(clock.audit_engine_clock());
    }

    #[test]
    fn tempo_map_drives_beat_and_bar_conversion() {
        let clock = EngineClockOrchestrator::new();
        assert_eq!(clock.samples_to_beats(96_000), 4.0);
        assert_eq!(clock.beats_to_samples(8.0), 192_000);
        let position = clock.get_musical_time(96_000);
        assert_eq!(position.bar, 2);
        assert_eq!(position.beat, 1);
        assert_eq!(position.sixteenth, 1);
        assert_eq!(position.tick, 0);
        assert_eq!(position.total_ticks, 4 * MusicalTime::TICKS_PER_BEAT);
    }
}

/// Authored repeat-section jump evaluation (batch 574): given
/// the current playhead, sorted non-overlapping `(start, end)`
/// sample sections, and their per-section "already jumped"
/// latches, returns the jump target when the playhead has
/// reached an unlatched section end. Reaching the end latches
/// the section (one jump per pass); moving the playhead back
/// before a section start re-arms it. Sections are evaluated
/// in order, so the earliest reached end wins.
pub fn repeat_jump_target(
    playhead: u64,
    sections: &[(u64, u64)],
    latched: &mut [bool],
) -> Option<u64> {
    repeat_jump_target_indexed(playhead, sections, latched).map(|(_, target)| target)
}

/// Indexed twin of [`repeat_jump_target`] (batch 588): returns
/// the jumped section's index so callers can mirror the latch
/// into driver-visible state (the bounce loop's jump must be
/// visible to the block stage filter, which owns the latches).
pub fn repeat_jump_target_indexed(
    playhead: u64,
    sections: &[(u64, u64)],
    latched: &mut [bool],
) -> Option<(usize, u64)> {
    for (index, (start, _)) in sections.iter().enumerate() {
        if playhead < *start {
            if let Some(slot) = latched.get_mut(index) {
                *slot = false;
            }
        }
    }
    for (index, (start, end)) in sections.iter().enumerate() {
        let already = latched.get(index).copied().unwrap_or(false);
        if playhead >= *end && !already {
            if let Some(slot) = latched.get_mut(index) {
                *slot = true;
            }
            return Some((index, *start));
        }
    }
    None
}

/// Nearest future authored-repeat boundary a chunk must stop
/// at (batch 574): the smallest section end strictly ahead of
/// the playhead whose section has not latched yet. Pure.
pub fn repeat_next_boundary(
    playhead: u64,
    sections: &[(u64, u64)],
    latched: &[bool],
) -> Option<u64> {
    sections
        .iter()
        .enumerate()
        .filter(|(index, (_, end))| {
            *end > playhead && !latched.get(*index).copied().unwrap_or(false)
        })
        .map(|(_, (_, end))| *end)
        .min()
}

/// Volta-aware note suppression (batch 585): inside an
/// authored repeat section, second-ending notes (volta 2) are
/// muted on the first pass (section not yet latched) and
/// first-ending notes (volta 1) on the repeat pass (latched).
/// Notes outside every section, and plain notes inside one,
/// always play. Pure; `latched` mirrors
/// [`repeat_jump_target`]'s per-section state.
pub fn volta_note_suppressed(
    note_start: u64,
    volta: u8,
    sections: &[(u64, u64)],
    latched: &[bool],
) -> bool {
    if volta == 0 || volta > 2 {
        return false;
    }
    for (index, (start, end)) in sections.iter().enumerate() {
        if note_start >= *start && note_start < *end {
            let repeated = latched.get(index).copied().unwrap_or(false);
            return (volta == 2 && !repeated) || (volta == 1 && repeated);
        }
    }
    false
}

#[cfg(test)]
mod chunk_plan_tests {
    use super::*;

    fn plan(
        remaining: u32,
        playing: bool,
        loop_enabled: bool,
        start: u64,
        end: u64,
        head: u64,
    ) -> u64 {
        hirari_engine_chunk_plan(remaining, playing, loop_enabled, start, end, head)
    }

    #[test]
    fn plain_blocks_are_capped_at_the_engine_block_size() {
        assert_eq!(plan(1024, true, true, 0, 100_000, 0), 1024);
        assert_eq!(plan(20_000, false, false, 0, 100_000, 0), 4096);
    }

    #[test]
    fn a_chunk_straddling_the_cycle_end_stops_at_the_boundary() {
        assert_eq!(plan(4096, true, true, 0, 10_000, 9_000), 1000);
        assert_eq!(plan(4096, true, false, 0, 10_000, 9_000), 4096);
        assert_eq!(plan(4096, true, true, 10_000, 10_000, 9_000), 4096);
    }

    #[test]
    fn authored_repeat_jumps_once_per_pass_and_rearms_before_start() {
        // Batch 574: reaching a section end jumps to its start
        // exactly once; seeking before the start re-arms it.
        let sections = [(100u64, 200u64), (300, 400)];
        let mut latched = [false, false];
        assert_eq!(repeat_jump_target(150, &sections, &mut latched), None);
        assert_eq!(repeat_jump_target(200, &sections, &mut latched), Some(100));
        assert_eq!(
            repeat_jump_target(200, &sections, &mut latched),
            None,
            "latched: second arrival falls through"
        );
        assert_eq!(repeat_jump_target(250, &sections, &mut latched), None);
        assert_eq!(repeat_jump_target(99, &sections, &mut latched), None);
        assert_eq!(
            repeat_jump_target(200, &sections, &mut latched),
            Some(100),
            "seeking before the start re-armed the section"
        );
        assert_eq!(repeat_jump_target(400, &sections, &mut latched), Some(300));
        assert_eq!(
            repeat_next_boundary(150, &sections, &latched),
            None,
            "both ends latched or passed: no boundary"
        );
    }

    #[test]
    fn repeat_boundary_is_the_nearest_unlatched_end() {
        let sections = [(100u64, 200u64), (300, 400)];
        let latched = [false, false];
        assert_eq!(repeat_next_boundary(150, &sections, &latched), Some(200));
        assert_eq!(repeat_next_boundary(50, &sections, &latched), Some(200));
        let latched = [true, false];
        assert_eq!(repeat_next_boundary(150, &sections, &latched), Some(400));
        assert_eq!(repeat_next_boundary(400, &sections, &latched), None);
    }

    #[test]
    fn volta_notes_mute_on_the_wrong_pass_only_inside_sections() {
        // Batch 585: first pass mutes volta 2, repeat pass
        // mutes volta 1; outside sections nothing mutes.
        let sections = [(100u64, 400u64)];
        assert!(volta_note_suppressed(200, 2, &sections, &[false]));
        assert!(!volta_note_suppressed(200, 2, &sections, &[true]));
        assert!(!volta_note_suppressed(200, 1, &sections, &[false]));
        assert!(volta_note_suppressed(200, 1, &sections, &[true]));
        assert!(!volta_note_suppressed(200, 0, &sections, &[true]));
        assert!(!volta_note_suppressed(50, 1, &sections, &[true]), "before section");
        assert!(!volta_note_suppressed(400, 1, &sections, &[true]), "at end is outside");
        assert!(!volta_note_suppressed(200, 3, &sections, &[true]), "invalid role passes");
    }

    #[test]
    fn a_playhead_on_the_cycle_end_requests_a_restart() {
        assert_eq!(
            plan(512, true, true, 0, 10_000, 10_000),
            CHUNK_RESTART_PLAYHEAD
        );
        assert_eq!(plan(512, false, true, 0, 10_000, 10_000), 512);
    }
}
