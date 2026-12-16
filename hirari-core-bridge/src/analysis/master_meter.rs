use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

const FIR: [[f32; 12]; 4] = [
    [
        -0.0017, 0.0076, -0.0223, 0.0531, -0.1130, 0.5763, 0.5763, -0.1130, 0.0531, -0.0223,
        0.0076, -0.0017,
    ],
    [
        -0.0007, 0.0033, -0.0104, 0.0264, -0.0645, 0.8123, 0.2812, -0.0711, 0.0354, -0.0157,
        0.0055, -0.0012,
    ],
    [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [
        -0.0012, 0.0055, -0.0157, 0.0354, -0.0711, 0.2812, 0.8123, -0.0645, 0.0264, -0.0104,
        0.0033, -0.0007,
    ],
];

/// Window for the live loudness-range history: 400ms mean energies,
/// the same block size `LoudnessAnalyzerEngine` accumulates its gated
/// distribution from offline.
const LRA_WINDOW_SECONDS: f64 = 0.4;
/// Bounded live history: the last 3600 windows (24 minutes at 400ms),
/// oldest overwritten in place.
const LRA_RING_CAPACITY: usize = 3600;
/// Windows required before a range is published: ~3.2s of audio. A
/// percentile span over one or two windows would be noise dressed as
/// a measurement, so the getter stays null below this.
const LRA_MIN_WINDOWS: usize = 8;

/// Fixed-capacity ring of 400ms window mean energies for the live
/// loudness range. Behind a mutex (not the DSP `UnsafeCell`) because
/// the snapshot reader is a UI-thread getter computing percentiles
/// outside the audio callback; the callback only takes the lock when
/// a window completes, roughly every 400ms.
struct LraHistory {
    energies: [f32; LRA_RING_CAPACITY],
    write: usize,
    count: usize,
}

impl LraHistory {
    fn new() -> Self {
        Self {
            energies: [0.0; LRA_RING_CAPACITY],
            write: 0,
            count: 0,
        }
    }

    fn push(&mut self, energy: f32) {
        self.energies[self.write] = energy;
        self.write = (self.write + 1) % LRA_RING_CAPACITY;
        self.count = (self.count + 1).min(LRA_RING_CAPACITY);
    }

    fn clear(&mut self) {
        self.write = 0;
        self.count = 0;
    }

    fn snapshot(&self) -> Vec<f64> {
        let mut values = Vec::with_capacity(self.count);
        if self.count < LRA_RING_CAPACITY {
            values.extend(self.energies[..self.count].iter().map(|e| f64::from(*e)));
        } else {
            values.extend(self.energies[self.write..].iter().map(|e| f64::from(*e)));
            values.extend(self.energies[..self.write].iter().map(|e| f64::from(*e)));
        }
        values
    }
}

/// Shared 4x FIR oversampler behind both the meter's decayed
/// per-block true peak and the analysis engine's cumulative true
/// peak (`stats[3]`). One implementation so the two readings cannot
/// drift: same polyphase coefficients, same tap order, same
/// non-finite-to-silence sanitising, same inclusion of the original
/// sample peak in the block maximum. Cost is the meter's existing
/// cost per block — 4 phases x 12 taps per channel per frame — now
/// paid once per path that consumes a block (the meter-fed path runs
/// it twice on identical samples: decayed display peak here, and
/// cumulative peak inside the analysis engine it feeds).
pub(crate) struct TruePeakOversampler {
    history_l: [f32; 6],
    history_r: [f32; 6],
}

impl Default for TruePeakOversampler {
    fn default() -> Self {
        Self {
            history_l: [0.0; 6],
            history_r: [0.0; 6],
        }
    }
}

impl TruePeakOversampler {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn reset(&mut self) {
        self.history_l.fill(0.0);
        self.history_r.fill(0.0);
    }

    /// Oversampled block maximum (linear, per channel) over this
    /// block: the largest absolute FIR-interpolated value, floored
    /// by the largest absolute original sample (non-finite samples
    /// count as silence). Updates the 6-sample history from the
    /// block tail. Blocks shorter than 6 frames shift the existing
    /// history left before appending, so short blocks still see the
    /// true preceding samples.
    pub(crate) fn process_block(&mut self, left: &[f32], right: &[f32]) -> (f32, f32) {
        let frames = left.len().min(right.len());
        if frames == 0 {
            return (0.0, 0.0);
        }
        let left = &left[..frames];
        let right = &right[..frames];
        let mut max_l = 0.0_f32;
        let mut max_r = 0.0_f32;
        let mut true_max_l = 0.0_f32;
        let mut true_max_r = 0.0_f32;

        for frame in 0..frames {
            let sample_l = if left[frame].is_finite() {
                left[frame].abs()
            } else {
                0.0
            };
            let sample_r = if right[frame].is_finite() {
                right[frame].abs()
            } else {
                0.0
            };
            max_l = max_l.max(sample_l);
            max_r = max_r.max(sample_r);

            for coefficients in &FIR {
                let mut poly_l = 0.0_f32;
                let mut poly_r = 0.0_f32;
                for (tap, coefficient) in coefficients.iter().enumerate() {
                    let index = frame as isize - tap as isize + 6;
                    if index >= -6 && index < frames as isize {
                        let (input_l, input_r) = if index < 0 {
                            let history_index = (index + 6) as usize;
                            (self.history_l[history_index], self.history_r[history_index])
                        } else {
                            let index = index as usize;
                            let l = if left[index].is_finite() {
                                left[index]
                            } else {
                                0.0
                            };
                            let r = if right[index].is_finite() {
                                right[index]
                            } else {
                                0.0
                            };
                            (l, r)
                        };
                        poly_l += input_l * coefficient;
                        poly_r += input_r * coefficient;
                    }
                }
                true_max_l = true_max_l.max(poly_l.abs());
                true_max_r = true_max_r.max(poly_r.abs());
            }
        }
        true_max_l = true_max_l.max(max_l);
        true_max_r = true_max_r.max(max_r);

        if frames >= 6 {
            for index in 0..6 {
                let source = frames - 6 + index;
                self.history_l[index] = if left[source].is_finite() {
                    left[source]
                } else {
                    0.0
                };
                self.history_r[index] = if right[source].is_finite() {
                    right[source]
                } else {
                    0.0
                };
            }
        } else {
            self.history_l.copy_within(frames..6, 0);
            self.history_r.copy_within(frames..6, 0);
            for index in 0..frames {
                self.history_l[6 - frames + index] = if left[index].is_finite() {
                    left[index]
                } else {
                    0.0
                };
                self.history_r[6 - frames + index] = if right[index].is_finite() {
                    right[index]
                } else {
                    0.0
                };
            }
        }
        (true_max_l, true_max_r)
    }
}

#[derive(Default)]
struct MeterDspState {
    sample_rate: f64,
    oversampler: TruePeakOversampler,
    /// Frame-weighted K-energy accumulator for the current LRA window;
    /// callback-owned, cleared by `reset` with the rest of the DSP state.
    lra_accum_energy: f64,
    lra_accum_frames: u64,
}

struct MeterCore {
    dsp: UnsafeCell<MeterDspState>,
    analysis: *mut c_void,
    goniometer: *mut c_void,
    peak_l: AtomicU32,
    peak_r: AtomicU32,
    true_peak_l: AtomicU32,
    true_peak_r: AtomicU32,
    rms_l: AtomicU32,
    rms_r: AtomicU32,
    lra_history: Mutex<LraHistory>,
    /// Cumulative-readings generation: incremented by every
    /// `hirari_master_meter_reset` (which `prepare` routes through, so
    /// exactly once per prepare). Readings published at generation N
    /// accumulated only since the reset that produced N; the
    /// loudness-preset epoch stamp keys on it to re-base after a
    /// reset instead of correcting post-reset readings from a
    /// pre-reset gain. Relaxed: the counter is only compared for
    /// equality across control-thread reads, never used to order DSP.
    generation: AtomicU64,
}

impl MeterDspState {
    fn new(sample_rate: f64) -> Self {
        Self {
            sample_rate,
            ..Self::default()
        }
    }

    fn reset(&mut self) {
        self.oversampler.reset();
        self.lra_accum_energy = 0.0;
        self.lra_accum_frames = 0;
    }

    fn process(&mut self, left: &[f32], right: &[f32], old: [f32; 6]) -> [f32; 6] {
        let frames = left.len().min(right.len());
        if frames == 0 || !crate::dsp_limits::is_supported_sample_rate(self.sample_rate) {
            return old;
        }
        let [old_peak_l, old_peak_r, old_true_l, old_true_r, old_rms_l, old_rms_r] = old;
        let mut sum_l = 0.0_f32;
        let mut sum_r = 0.0_f32;
        let mut max_l = 0.0_f32;
        let mut max_r = 0.0_f32;

        for frame in 0..frames {
            let sample_l = if left[frame].is_finite() {
                left[frame].abs()
            } else {
                0.0
            };
            let sample_r = if right[frame].is_finite() {
                right[frame].abs()
            } else {
                0.0
            };
            sum_l += sample_l * sample_l;
            sum_r += sample_r * sample_r;
            max_l = max_l.max(sample_l);
            max_r = max_r.max(sample_r);
        }
        let (true_max_l, true_max_r) =
            self.oversampler.process_block(&left[..frames], &right[..frames]);

        let peak_l = max_l.max(old_peak_l * 0.999);
        let peak_r = max_r.max(old_peak_r * 0.999);
        let true_peak_l = true_max_l.max(old_true_l * 0.999);
        let true_peak_r = true_max_r.max(old_true_r * 0.999);

        let rms_block_l = (sum_l / (frames as f32 + 1.0e-10)).sqrt();
        let rms_block_r = (sum_r / (frames as f32 + 1.0e-10)).sqrt();
        let alpha = 1.0 - (-(frames as f32) / (self.sample_rate * 0.3) as f32).exp();
        let rms_l = old_rms_l + alpha * (rms_block_l - old_rms_l);
        let rms_r = old_rms_r + alpha * (rms_block_r - old_rms_r);

        [peak_l, peak_r, true_peak_l, true_peak_r, rms_l, rms_r]
    }
}

#[no_mangle]
pub extern "C" fn hirari_master_meter_create(sample_rate: f64) -> *mut c_void {
    let sample_rate =
        if sample_rate.is_finite() && crate::dsp_limits::is_supported_sample_rate(sample_rate) {
            sample_rate
        } else {
            44_100.0
        };
    Box::into_raw(Box::new(MeterCore {
        dsp: UnsafeCell::new(MeterDspState::new(sample_rate)),
        analysis: crate::analysis_engine::hirari_analysis_engine_create(sample_rate),
        goniometer: crate::goniometer::hirari_goniometer_create(),
        peak_l: AtomicU32::new(0.0_f32.to_bits()),
        peak_r: AtomicU32::new(0.0_f32.to_bits()),
        true_peak_l: AtomicU32::new(0.0_f32.to_bits()),
        true_peak_r: AtomicU32::new(0.0_f32.to_bits()),
        rms_l: AtomicU32::new(0.0_f32.to_bits()),
        rms_r: AtomicU32::new(0.0_f32.to_bits()),
        lra_history: Mutex::new(LraHistory::new()),
        generation: AtomicU64::new(0),
    }))
    .cast()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_master_meter_destroy(state: *mut c_void) {
    if !state.is_null() {
        let core = unsafe { Box::from_raw(state.cast::<MeterCore>()) };
        unsafe {
            crate::analysis_engine::hirari_analysis_engine_destroy(core.analysis);
            crate::goniometer::hirari_goniometer_destroy(core.goniometer);
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_master_meter_prepare(state: *mut c_void, sample_rate: f64) {
    if state.is_null() {
        return;
    }
    let core = unsafe { &*state.cast::<MeterCore>() };
    let dsp = unsafe { &mut *core.dsp.get() };
    dsp.sample_rate =
        if sample_rate.is_finite() && crate::dsp_limits::is_supported_sample_rate(sample_rate) {
            sample_rate
        } else {
            44_100.0
        };
    dsp.reset();
    unsafe { hirari_master_meter_reset(state) };
}

#[no_mangle]
pub unsafe extern "C" fn hirari_master_meter_reset(state: *mut c_void) {
    if state.is_null() {
        return;
    }
    let core = unsafe { &*state.cast::<MeterCore>() };
    unsafe { (*core.dsp.get()).reset() };
    // The LRA ring follows the same lifecycle as the rest of the meter
    // reset (prepare re-runs this): a new programme starts with no
    // published range until enough new windows accumulate. The
    // analysis engine's cumulative stats (integrated/short-term/peak)
    // reset with it, so a seek/stop into a new programme does not
    // inherit the previous programme's integrated loudness.
    core.lra_history
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
    unsafe { crate::analysis_engine::hirari_analysis_engine_reset(core.analysis) };
    core.peak_l.store(0.0_f32.to_bits(), Ordering::Relaxed);
    core.peak_r.store(0.0_f32.to_bits(), Ordering::Relaxed);
    core.true_peak_l.store(0.0_f32.to_bits(), Ordering::Relaxed);
    (*core)
        .true_peak_r
        .store(0.0_f32.to_bits(), Ordering::Relaxed);
    core.rms_l.store(0.0_f32.to_bits(), Ordering::Relaxed);
    core.rms_r.store(0.0_f32.to_bits(), Ordering::Relaxed);
    // Every reset starts a new cumulative-readings epoch. `prepare`
    // reaches this through its `hirari_master_meter_reset` call, so
    // prepare (every device/project re-prepare) increments exactly
    // once — never twice for the `dsp.reset()` prepare also runs.
    core.generation.fetch_add(1, Ordering::Relaxed);
}

#[no_mangle]
pub unsafe extern "C" fn hirari_master_meter_process(
    state: *mut c_void,
    left: *const f32,
    right: *const f32,
    frames: usize,
) {
    if state.is_null() || left.is_null() || right.is_null() {
        return;
    }
    let core = unsafe { &*state.cast::<MeterCore>() };
    let dsp = unsafe { &mut *core.dsp.get() };
    let left = unsafe { std::slice::from_raw_parts(left, frames) };
    let right = unsafe { std::slice::from_raw_parts(right, frames) };
    let old = [
        f32::from_bits(core.peak_l.load(Ordering::Relaxed)),
        f32::from_bits(core.peak_r.load(Ordering::Relaxed)),
        f32::from_bits(core.true_peak_l.load(Ordering::Relaxed)),
        f32::from_bits(core.true_peak_r.load(Ordering::Relaxed)),
        f32::from_bits(core.rms_l.load(Ordering::Relaxed)),
        f32::from_bits(core.rms_r.load(Ordering::Relaxed)),
    ];
    let next = dsp.process(left, right, old);
    core.peak_l.store(next[0].to_bits(), Ordering::Relaxed);
    core.peak_r.store(next[1].to_bits(), Ordering::Relaxed);
    core.true_peak_l.store(next[2].to_bits(), Ordering::Relaxed);
    core.true_peak_r.store(next[3].to_bits(), Ordering::Relaxed);
    core.rms_l.store(next[4].to_bits(), Ordering::Relaxed);
    core.rms_r.store(next[5].to_bits(), Ordering::Relaxed);
    unsafe {
        crate::analysis_engine::hirari_analysis_engine_update(
            core.analysis,
            left.as_ptr(),
            right.as_ptr(),
            frames as u32,
            dsp.sample_rate,
        );
        crate::goniometer::hirari_goniometer_process(
            core.goniometer,
            left.as_ptr(),
            right.as_ptr(),
            frames,
        );
    }
    // Live loudness-range history: fold this block's K-weighted mean
    // energy into the current ~400ms window and publish the window
    // mean energy to the ring when it fills. The mean energy is
    // recovered from the analysis engine's momentary loudness stat —
    // inverting its `-0.691 + 10*log10(mean_energy)` — because that
    // stat is the only live read of the K-weighted energy; the
    // round-trip costs a f32 log/exp pair per block and no allocation.
    if crate::dsp_limits::is_supported_sample_rate(dsp.sample_rate) && frames > 0 {
        let mut stats = [0.0f32; 4];
        unsafe {
            crate::analysis_engine::hirari_analysis_engine_get_stats(
                core.analysis,
                stats.as_mut_ptr(),
            );
        }
        let momentary = f64::from(stats[0]);
        if momentary.is_finite() {
            let mean_energy = 10f64.powf((momentary + 0.691) / 10.0);
            dsp.lra_accum_energy += mean_energy * frames as f64;
            dsp.lra_accum_frames += frames as u64;
            let window_frames = (dsp.sample_rate * LRA_WINDOW_SECONDS).round().max(1.0) as u64;
            if dsp.lra_accum_frames >= window_frames {
                let window_energy = dsp.lra_accum_energy / dsp.lra_accum_frames as f64;
                dsp.lra_accum_energy = 0.0;
                dsp.lra_accum_frames = 0;
                if window_energy.is_finite() && window_energy >= 0.0 {
                    core.lra_history
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .push(window_energy as f32);
                }
            }
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_master_meter_get(state: *const c_void, field: u32) -> f32 {
    if state.is_null() {
        return 0.0;
    }
    let core = unsafe { &*state.cast::<MeterCore>() };
    let value = match field {
        0 => core.peak_l.load(Ordering::Relaxed),
        1 => core.peak_r.load(Ordering::Relaxed),
        2 => core.true_peak_l.load(Ordering::Relaxed),
        3 => core.true_peak_r.load(Ordering::Relaxed),
        4 => core.rms_l.load(Ordering::Relaxed),
        5 => core.rms_r.load(Ordering::Relaxed),
        _ => return 0.0,
    };
    f32::from_bits(value)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_master_meter_analysis_stats(
    state: *const c_void,
    output: *mut f32,
) {
    if let Some(core) = unsafe { state.cast::<MeterCore>().as_ref() } {
        unsafe { crate::analysis_engine::hirari_analysis_engine_get_stats(core.analysis, output) };
    }
}

/// Live loudness range (EBU R128) over the meter's 400ms window-energy
/// ring, computed with the offline analyzer's gating and percentiles
/// (`loudness_analyzer::loudness_range_from_block_energies` — the
/// integrated value is gated from the same ring, so the range and its
/// gate always describe the same audio, and a meter reset clears
/// both together). `None` until at least `LRA_MIN_WINDOWS` windows
/// have accumulated, or when the ring is programme silence.
///
/// Plain internal Rust fn, not a new FFI export: the only caller is
/// the in-crate diagnostic getter.
///
/// # Safety
/// `state` must be a live handle from `hirari_master_meter_create`
/// (or null, which yields `None`).
pub unsafe fn hirari_master_meter_loudness_range(state: *const c_void) -> Option<f32> {
    let core = unsafe { state.cast::<MeterCore>().as_ref() }?;
    let energies = {
        let history = core
            .lra_history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if history.count < LRA_MIN_WINDOWS {
            return None;
        }
        history.snapshot()
    };
    crate::loudness_analyzer::loudness_range_from_block_energies(&energies)
}

/// Current cumulative-readings generation of the meter (`None` for a
/// null state). Starts at 0 at creation and increments by one on
/// every `hirari_master_meter_reset` — including the reset every
/// `hirari_master_meter_prepare` runs — so generation equality is
/// exactly "no reset since the readings started accumulating".
/// Also published as the `generation` field of
/// `master_loudness_range_json` (the diagnostic twin of the sibling
/// loudness reads), read through this getter so the JSON and the
/// epoch stamp share one counter.
///
/// # Safety
/// `state` must be a live handle from `hirari_master_meter_create`
/// (or null, which yields `None`).
pub unsafe fn hirari_master_meter_generation_value(state: *const c_void) -> Option<u64> {
    let core = unsafe { state.cast::<MeterCore>().as_ref() }?;
    Some(core.generation.load(Ordering::Relaxed))
}

/// FFI form of [`hirari_master_meter_generation_value`]; a null state
/// reads as `u64::MAX`, a sentinel no reachable reset count equals.
#[no_mangle]
pub unsafe extern "C" fn hirari_master_meter_generation(state: *const c_void) -> u64 {
    unsafe { hirari_master_meter_generation_value(state) }.unwrap_or(u64::MAX)
}

#[cfg(test)]
mod loudness_range_tests {
    use super::*;

    struct Meter(*mut c_void);

    impl Meter {
        fn new() -> Self {
            let state = hirari_master_meter_create(48_000.0);
            assert!(!state.is_null());
            Self(state)
        }

        fn range(&self) -> Option<f32> {
            unsafe { hirari_master_meter_loudness_range(self.0) }
        }

        fn generation(&self) -> Option<u64> {
            unsafe { hirari_master_meter_generation_value(self.0) }
        }

        fn feed(&self, amplitude: f32, seconds: usize) {
            let total = 48_000 * seconds;
            let samples: Vec<f32> = (0..total)
                .map(|i| {
                    amplitude * ((2.0 * std::f32::consts::PI * 1_000.0 * i as f32) / 48_000.0).sin()
                })
                .collect();
            for chunk in samples.chunks(512) {
                unsafe {
                    hirari_master_meter_process(
                        self.0,
                        chunk.as_ptr(),
                        chunk.as_ptr(),
                        chunk.len(),
                    );
                }
            }
        }

        /// Loud / quiet / loud, 2s each: enough 400ms windows of each
        /// level for the percentiles to span the level change
        /// (20*log10(0.5/0.2) = ~8 LU) without any window gating out.
        fn feed_programme(&self) {
            self.feed(0.5, 2);
            self.feed(0.2, 2);
            self.feed(0.5, 2);
        }
    }

    impl Drop for Meter {
        fn drop(&mut self) {
            unsafe { hirari_master_meter_destroy(self.0) };
        }
    }

    #[test]
    fn live_loudness_range_publishes_after_real_meter_updates() {
        let meter = Meter::new();
        // No audio yet: no history, no invented range.
        assert_eq!(meter.range(), None);
        assert_eq!(
            unsafe { hirari_master_meter_loudness_range(std::ptr::null()) },
            None
        );

        meter.feed_programme();
        let range = meter.range().expect("range after programme audio");
        assert!(
            range.is_finite() && (0.0..=70.0).contains(&range),
            "got {range}"
        );
        assert!(range > 4.0 && range < 12.0, "got {range}");

        // The meter reset lifecycle (also run by prepare) clears the
        // history: the range goes back to unpublished, then rebuilds
        // from new audio only. The analysis engine's cumulative
        // integrated/short-term stats reset with it (no inheriting a
        // previous programme's loudness across a seek/stop).
        let mut stats = [0.0f32; 4];
        unsafe { hirari_master_meter_analysis_stats(meter.0, stats.as_mut_ptr()) };
        assert!(
            stats[2] > -70.0 && stats[1] > -70.0,
            "stats before reset: {stats:?}"
        );
        unsafe { hirari_master_meter_reset(meter.0) };
        assert_eq!(meter.range(), None);
        unsafe { hirari_master_meter_analysis_stats(meter.0, stats.as_mut_ptr()) };
        assert_eq!(
            stats,
            [-70.0, -70.0, -70.0, -100.0],
            "analysis stats after reset"
        );
        meter.feed_programme();
        assert!(
            meter.range().is_some_and(|r| r > 4.0),
            "got {:?}",
            meter.range()
        );
    }

    #[test]
    fn generation_increments_on_every_reset_and_once_per_prepare() {
        let meter = Meter::new();
        assert_eq!(meter.generation(), Some(0), "creation starts generation 0");
        assert_eq!(
            unsafe { hirari_master_meter_generation_value(std::ptr::null()) },
            None
        );
        assert_eq!(
            unsafe { hirari_master_meter_generation(std::ptr::null()) },
            u64::MAX,
            "null state reads as the FFI sentinel"
        );
        meter.feed(0.5, 1);
        assert_eq!(meter.generation(), Some(0), "processing never bumps it");

        unsafe { hirari_master_meter_reset(meter.0) };
        assert_eq!(meter.generation(), Some(1));
        unsafe { hirari_master_meter_reset(meter.0) };
        assert_eq!(meter.generation(), Some(2));

        // Prepare re-runs the reset lifecycle, so the re-prepare path
        // that fires on every prepare_to_play / project load bumps
        // the generation exactly once per prepare.
        unsafe { hirari_master_meter_prepare(meter.0, 44_100.0) };
        assert_eq!(meter.generation(), Some(3));
        unsafe { hirari_master_meter_prepare(meter.0, 48_000.0) };
        assert_eq!(meter.generation(), Some(4));
        unsafe { hirari_master_meter_reset(std::ptr::null_mut()) };
        assert_eq!(meter.generation(), Some(4), "null reset is a no-op");
    }

    #[test]
    fn process_refuses_rates_outside_the_shared_range() {
        // create/prepare already hold stored rates inside the shared
        // range, but a hand-built state must not let the process-side
        // guards admit rates the entrances would refuse.
        let old = [1.0, 2.0, 3.0, 4.0, 0.5, 0.25];
        let loud = [0.5f32; 16];
        for rejected in [0.0, -1.0, 100.0, 7_999.9, 384_000.1, f64::NAN, f64::INFINITY] {
            let mut state = MeterDspState::new(rejected);
            assert_eq!(
                state.process(&loud, &loud, old),
                old,
                "rate {rejected} must be refused"
            );
        }
        for accepted in [8_000.0, 48_000.0, 384_000.0] {
            let mut state = MeterDspState::new(accepted);
            assert_ne!(
                state.process(&loud, &loud, [0.0; 6]),
                [0.0; 6],
                "rate {accepted} must process"
            );
        }
    }

    #[test]
    fn live_loudness_range_stays_unpublished_for_silence() {
        let meter = Meter::new();
        // Plenty of windows, all silence: the absolute gate leaves no
        // programme, so there is still no honest range to publish.
        meter.feed(0.0, 4);
        assert_eq!(meter.range(), None);
    }
}
