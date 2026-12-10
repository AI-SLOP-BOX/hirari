//! Master-gain edit policy.
//!
//! The engine keeps the atomic because the audio callback reads it every
//! block, but the admission range and the undo decision live here: the current
//! value is read back, the new one is written, and a single `Master Gain`
//! history entry is recorded only when the value actually changed.
//!
//! Every entry point runs on the control thread.

/// Project master gain is limited to unity-plus-headroom; negative and
/// non-finite values are refused before the engine is touched.
pub fn admit_master_gain(value: f32) -> bool {
    value.is_finite() && (0.0..=2.0).contains(&value)
}

// Master gain at which the live meter's cumulative loudness readings
// are understood to have accumulated (their measurement epoch), for
// the loudness-preset correction in `loudness.rs`.
//
// The meter integrates since its last reset and is never reset by a
// gain change (resetting it from this control thread would race the
// audio callback's DSP state), so a preset click cannot assume the
// readings were measured at the current gain. But the meter *is*
// reset by every `prepare` (`hirari_master_meter_prepare` routes
// through `hirari_master_meter_reset`, and prepare runs on every
// device re-prepare and project load), and each reset restarts the
// accumulation at whatever gain is live then. A stamp that never
// re-bases therefore points at a pre-reset gain the post-reset
// readings never accumulated at — with a fader move in between the
// preset ceiling could land decibels over. The stamp is accordingly
// keyed by *both* identities that define an epoch:
//
// * the engine handle (`AudioEngine` address — the stable identity
//   behind a `HirariCore`, reachable from both this host's
//   `&AudioEngine` seam and the UI's `&HirariCore`), and
// * the meter generation (see `master_meter.rs`: incremented by
//   every meter reset, prepare included), read through the getter
//   FFI — the declared plumbing choice, since the
//   `master_loudness_range_json` builder is outside this change's
//   ownership and gains the field additively only in a follow-up.
//
// Stamp rules (the audited convergence contract):
//
// * no stamp yet: the first stamper wins — a host-mediated gain
//   change stamps the *pre-change* gain, and the master card's
//   paint path stamps the gain it first observes (the common
//   never-touched-the-slider case: readings at the startup gain);
// * same engine, same generation: the stamp NEVER re-bases on a
//   gain change. That permanence is what makes repeat preset
//   clicks converge (corrected target is the same absolute gain,
//   delta ~0) with no fingerprint side-table;
// * same engine, generation advanced (a reset intervened): the
//   next paint — or, failing that, the apply-time resolution —
//   re-bases the stamp to the gain live at that first observation
//   after the reset. Declared approximation: readings accumulated
//   since the reset are at that gain only if the fader was not
//   dragged between the reset and the first paint/apply; a drag
//   in that window makes the post-reset epoch mixed-gain;
// * different engine: paint/host stamping establishes the new
//   engine's own stamp prospectively (it replaces the old one),
//   but apply-time resolution REFUSES a stamp belonging to another
//   engine — consuming it would correct one core's readings from
//   another core's gain. (Residual: an engine address reused after
//   its core was dropped could alias a stale stamp, but only
//   together with an equal meter generation.)
//
// Mixed-gain residual, declared: readings accumulated across
// several gains within one generation are corrected by the single
// ratio from the stamped gain. Exact for single-gain epochs and
// for repeat clicks (the audited cases); approximate otherwise.
//
// Thread-local, like the UI preset selection: the app drives gain
// edits and preset clicks from its one UI thread, and parallel test
// threads stay isolated. Gain changes that bypass this host (the
// mixer master-fader drag, project load/rollback engine writes) do
// not stamp here; they are covered only insofar as the generation
// re-base or a later paint/host change observes them.

/// A resolved measurement epoch: the meter generation the readings
/// accumulated in, and the master gain they accumulated at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MasterGainMeasurementEpoch {
    pub generation: u64,
    pub gain: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct MasterGainEpochStamp {
    engine_id: usize,
    generation: u64,
    gain: f32,
}

thread_local! {
    static MASTER_GAIN_MEASUREMENT_EPOCH: std::cell::RefCell<Option<MasterGainEpochStamp>> =
        std::cell::RefCell::new(None);
}

fn usable_epoch_gain(gain: f32) -> bool {
    // A muted zero measured only silence; non-finite/out-of-range
    // gains measure nothing a ratio could honestly correct.
    gain.is_finite() && gain > 0.0 && gain <= 2.0
}

fn engine_id(engine: &crate::AudioEngine) -> usize {
    engine as *const crate::AudioEngine as usize
}

fn meter_generation(engine: &crate::AudioEngine) -> Option<u64> {
    let state = crate::get_unified_engine(engine).meter_state();
    if state == 0 {
        return None;
    }
    unsafe {
        crate::master_meter::hirari_master_meter_generation_value(
            state as *const std::ffi::c_void,
        )
    }
}

/// Records `gain` as the epoch for `engine` at its current meter
/// generation when no stamp covers this (engine, generation) pair —
/// first stamp, same-engine generation advance, or a new engine
/// establishing its own stamp. Within one (engine, generation) the
/// existing stamp always wins.
fn note_epoch_gain_for_engine(engine: &crate::AudioEngine, gain: f32) {
    if !usable_epoch_gain(gain) {
        return;
    }
    let Some(generation) = meter_generation(engine) else {
        return;
    };
    let id = engine_id(engine);
    MASTER_GAIN_MEASUREMENT_EPOCH.with(|epoch| {
        let mut epoch = epoch.borrow_mut();
        let stamp_needed = match *epoch {
            None => true,
            Some(stamp) => stamp.engine_id != id || stamp.generation != generation,
        };
        if stamp_needed {
            *epoch = Some(MasterGainEpochStamp {
                engine_id: id,
                generation,
                gain,
            });
        }
    });
}

/// Paint-path stamp for `core`: the first paint of each meter
/// generation stamps the gain live at that paint (see the module
/// stamp rules). Later paints within the generation never re-base.
pub fn note_master_gain_measurement_epoch(core: &crate::HirariCore) {
    let Some(engine) = core.engine_opt() else {
        return;
    };
    note_epoch_gain_for_engine(engine, engine.get_master_gain());
}

/// Apply-path resolution for `core`'s measurement epoch.
///
/// * stamp for this engine at the current generation: it wins;
/// * stamp for this engine at an older generation (the meter was
///   reset since): re-bases the stamp to the gain live now — the
///   first apply after the reset is the observing paint that never
///   happened — and returns it;
/// * no stamp, a stamp for a different engine, an unreadable meter
///   generation, or an unusable live gain: `None`, and the caller
///   refuses rather than applying another epoch's correction.
pub fn master_gain_measurement_epoch(
    core: &crate::HirariCore,
) -> Option<MasterGainMeasurementEpoch> {
    let engine = core.engine_opt()?;
    let id = engine_id(engine);
    let generation = meter_generation(engine)?;
    let stamp = MASTER_GAIN_MEASUREMENT_EPOCH.with(|epoch| *epoch.borrow());
    match stamp {
        Some(stamp) if stamp.engine_id == id && stamp.generation == generation => {
            Some(MasterGainMeasurementEpoch {
                generation,
                gain: stamp.gain,
            })
        }
        Some(stamp) if stamp.engine_id == id => {
            let gain = engine.get_master_gain();
            if !usable_epoch_gain(gain) {
                return None;
            }
            MASTER_GAIN_MEASUREMENT_EPOCH.with(|epoch| {
                *epoch.borrow_mut() = Some(MasterGainEpochStamp {
                    engine_id: id,
                    generation,
                    gain,
                });
            });
            Some(MasterGainMeasurementEpoch { generation, gain })
        }
        // None: no epoch was ever stamped for any engine on this
        // thread. Other engine: cross-core stamp, refused above all.
        _ => None,
    }
}

/// Applies a master-gain edit and records its history entry.
///
/// `engine` is the facade the audio configuration lives behind, and the undo
/// and log addresses are the ones the core was handed at construction, so the
/// undo pair lands in the same history the engine's own edits use.
pub(crate) fn set_master_gain(
    engine: &crate::AudioEngine,
    undo_state: usize,
    log_state: usize,
    value: f32,
    record_undo: bool,
) -> bool {
    if !admit_master_gain(value) {
        return false;
    }
    let before = engine.get_master_gain();
    if !engine.set_master_gain(value) {
        return false;
    }
    // First host-mediated change of this (engine, generation)
    // epochs the readings accumulated up to `before`; see the
    // stamp rules at `MASTER_GAIN_MEASUREMENT_EPOCH`.
    note_epoch_gain_for_engine(engine, before);
    if record_undo && before != value {
        let engine_ptr: *const crate::AudioEngine = engine;
        // Undo replays the stored value through the same façade setter. The
        // callbacks are owned by the engine's history, which is destroyed with
        // the engine, so the pointer stays valid for as long as they exist.
        // Replays stamp the epoch the same way (pre-change gain wins when
        // the epoch is still unknown after an out-of-band first move).
        crate::record_external_action(
            undo_state as *mut std::ffi::c_void,
            log_state as *const std::ffi::c_void,
            "Master Gain",
            move || unsafe {
                let current = (*engine_ptr).get_master_gain();
                (*engine_ptr).set_master_gain(before);
                note_epoch_gain_for_engine(&*engine_ptr, current);
            },
            move || unsafe {
                let current = (*engine_ptr).get_master_gain();
                (*engine_ptr).set_master_gain(value);
                note_epoch_gain_for_engine(&*engine_ptr, current);
            },
        );
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn master_gain_admission_range_matches_engine_contract() {
        assert!(admit_master_gain(0.0));
        assert!(admit_master_gain(1.0));
        assert!(admit_master_gain(2.0));
        assert!(!admit_master_gain(-0.001));
        assert!(!admit_master_gain(2.001));
        assert!(!admit_master_gain(f32::NAN));
        assert!(!admit_master_gain(f32::INFINITY));
    }

    fn epoch_gain(core: &crate::HirariCore) -> Option<f32> {
        master_gain_measurement_epoch(core).map(|epoch| epoch.gain)
    }

    #[test]
    fn measurement_epoch_stamps_once_per_generation_and_rebases_after_reset() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let engine = core.engine_opt().expect("offline core has an engine");
        assert_eq!(epoch_gain(&core), None);
        // Unusable epochs never stamp: muted/non-finite gains
        // measured no programme to correct against.
        for gain in [0.0, -1.0, 2.5, f32::NAN, f32::INFINITY] {
            note_epoch_gain_for_engine(engine, gain);
            assert_eq!(epoch_gain(&core), None, "gain {gain}");
        }
        let generation = meter_generation(engine).expect("live meter generation");
        note_epoch_gain_for_engine(engine, 1.25);
        assert_eq!(
            master_gain_measurement_epoch(&core),
            Some(MasterGainMeasurementEpoch {
                generation,
                gain: 1.25
            })
        );
        // Later gains within the same generation never re-base:
        // preset correction is relative to this stamp for the
        // whole generation (what makes repeat clicks converge).
        note_epoch_gain_for_engine(engine, 0.5);
        assert_eq!(epoch_gain(&core), Some(1.25));

        // A meter reset (prepare_to_play re-prepares the meter on
        // every call, as a device/project prepare does) advances
        // the generation; the next resolution re-bases the stamp
        // to the gain live at that first observation after reset.
        let live_gain = engine.get_master_gain();
        let unified = crate::get_unified_engine(engine);
        assert!(unified.prepare_to_play(48_000.0, 256));
        assert_eq!(
            meter_generation(engine),
            Some(generation + 1),
            "prepare must bump the meter generation exactly once"
        );
        assert_eq!(
            master_gain_measurement_epoch(&core),
            Some(MasterGainMeasurementEpoch {
                generation: generation + 1,
                gain: live_gain
            }),
            "stale-generation stamp must re-base to the post-reset gain"
        );
        // The re-based stamp then wins for the new generation.
        note_epoch_gain_for_engine(engine, 0.5);
        assert_eq!(epoch_gain(&core), Some(live_gain));
    }

    #[test]
    fn host_gain_changes_stamp_the_pre_change_gain_as_epoch() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let before = core.master_gain();
        assert!(
            before.is_finite() && before > 0.0 && before <= 2.0,
            "unexpected default master gain {before}"
        );
        assert_eq!(epoch_gain(&core), None);
        assert!(core.set_master_gain(1.5));
        assert_eq!(
            epoch_gain(&core),
            Some(before),
            "first host change epochs the readings accumulated at {before}"
        );
        assert!(core.set_master_gain(0.75));
        assert_eq!(
            epoch_gain(&core),
            Some(before),
            "second host change must not re-base the epoch"
        );
    }

    #[test]
    fn cross_core_stamp_is_refused_for_apply_but_paint_stamps_own_core() {
        let core_a = crate::HirariCore::new_offline().expect("offline core A must initialize");
        let core_b = crate::HirariCore::new_offline().expect("offline core B must initialize");
        // Stamp core A's epoch (keep A alive throughout: identity is
        // its engine address).
        assert!(core_a.set_master_gain(1.5));
        assert!(epoch_gain(&core_a).is_some());
        // Apply-time resolution for another core refuses the stamp
        // outright instead of correcting B's readings from A's gain.
        assert_eq!(
            epoch_gain(&core_b),
            None,
            "core B must not consume core A's measurement epoch"
        );
        // A paint for B establishes B's own epoch prospectively...
        note_master_gain_measurement_epoch(&core_b);
        assert_eq!(epoch_gain(&core_b), Some(core_b.master_gain()));
        // ...and the single thread-local stamp no longer covers A.
        assert_eq!(epoch_gain(&core_a), None);
    }

    #[test]
    fn reset_then_gain_change_then_click_lands_ceiling_correct() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let engine = core.engine_opt().expect("offline core has an engine");

        // Epoch 1: readings accumulate at gain 1.0 (storage-level
        // set bypasses the host stamp; the paint-path note stamps).
        assert!(engine.set_master_gain(1.0));
        note_master_gain_measurement_epoch(&core);
        assert_eq!(epoch_gain(&core), Some(1.0));
        let generation_before_reset =
            master_gain_measurement_epoch(&core).expect("stamped epoch").generation;

        // The meter resets (prepare/project-load path): readings
        // restart. First paint after the reset re-bases the stamp
        // to the gain live then (still 1.0).
        assert!(crate::get_unified_engine(engine).prepare_to_play(48_000.0, 256));
        note_master_gain_measurement_epoch(&core);
        let epoch = master_gain_measurement_epoch(&core).expect("re-based epoch");
        assert_eq!(epoch.gain, 1.0);
        assert_eq!(epoch.generation, generation_before_reset + 1);

        // Fader drag within the new generation never re-bases.
        assert!(core.set_master_gain(1.5));

        // Click with the post-reset epoch readings (-20 LUFS
        // peaking -2 dBTP at gain 1.0): the ceiling-correct
        // absolute gain is 1.0 * 10^(1/20) ~= 1.1220184. Under the
        // pre-fix unkeyed stamp the same sequence corrected from
        // the stale pre-reset gain and could land ~6 dB over.
        let epoch = master_gain_measurement_epoch(&core).expect("epoch after drag");
        assert_eq!(epoch.gain, 1.0, "drag must not re-base the epoch");
        let target = crate::loudness::LoudnessPreset::Streaming
            .target_master_gain_from_epoch(core.master_gain(), Some(epoch.gain), -20.0, Some(-2.0))
            .expect("ceiling-bound target");
        assert!(
            (target - 1.122_018_4).abs() < 1e-4,
            "expected ceiling-correct 1.1220184, got {target}"
        );
    }
}
