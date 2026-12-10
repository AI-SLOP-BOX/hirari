//! Sparse, bounded parameter cache used to replay third-party plugin controls
//! after an isolated worker restarts.

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicU8, Ordering};

const CAPACITY: usize = 4096;

struct Slot {
    state: AtomicU8,
    parameter_id: AtomicU32,
    value_bits: AtomicU64,
}

impl Slot {
    fn new() -> Self {
        Self {
            state: AtomicU8::new(0),
            parameter_id: AtomicU32::new(0),
            value_bits: AtomicU64::new(0.0f64.to_bits()),
        }
    }
}

pub(crate) struct Snapshot {
    slots: Box<[Slot]>,
}

impl Snapshot {
    pub(crate) fn new() -> Self {
        Self {
            slots: (0..CAPACITY)
                .map(|_| Slot::new())
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        }
    }

    fn start(parameter_id: u32) -> usize {
        (u64::from(parameter_id).wrapping_mul(2_654_435_761) as usize) & (CAPACITY - 1)
    }

    pub(crate) fn set(&self, parameter_id: u32, value: f64) -> bool {
        if !value.is_finite() {
            return false;
        }
        let start = Self::start(parameter_id);
        for probe in 0..CAPACITY {
            let slot = &self.slots[(start + probe) & (CAPACITY - 1)];
            let mut state = slot.state.load(Ordering::Acquire);
            if state == 1 {
                for _ in 0..8 {
                    if state != 1 {
                        break;
                    }
                    state = slot.state.load(Ordering::Acquire);
                }
                if state == 1 {
                    return false;
                }
            }
            if state == 2 {
                if slot.parameter_id.load(Ordering::Relaxed) == parameter_id {
                    slot.value_bits.store(value.to_bits(), Ordering::Release);
                    return true;
                }
                continue;
            }
            if state != 0 {
                continue;
            }
            if slot
                .state
                .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                continue;
            }
            slot.parameter_id.store(parameter_id, Ordering::Relaxed);
            slot.value_bits.store(value.to_bits(), Ordering::Relaxed);
            slot.state.store(2, Ordering::Release);
            return true;
        }
        false
    }

    /// Seeds `value` only when no value is stored for `parameter_id`
    /// yet; an existing entry (a user edit or a restored project /
    /// automation value remembered through `set`) always wins.
    /// Returns true exactly when this call inserted the value.
    ///
    /// The check and the insert are one scan under the same slot-claim
    /// protocol as `set` (state 0 -> CAS claim -> state 2 publish), so
    /// a concurrent `set` for the same id cannot be overwritten by a
    /// stale default seeded afterwards — the race a separate
    /// get-then-set pair at the host level would leave open. A slot
    /// still being claimed by a concurrent writer reports false
    /// (mirroring `set`), leaving the claimant's value in place.
    pub(crate) fn set_if_absent(&self, parameter_id: u32, value: f64) -> bool {
        if !value.is_finite() {
            return false;
        }
        let start = Self::start(parameter_id);
        for probe in 0..CAPACITY {
            let slot = &self.slots[(start + probe) & (CAPACITY - 1)];
            let mut state = slot.state.load(Ordering::Acquire);
            if state == 1 {
                for _ in 0..8 {
                    if state != 1 {
                        break;
                    }
                    state = slot.state.load(Ordering::Acquire);
                }
                if state == 1 {
                    return false;
                }
            }
            if state == 2 {
                if slot.parameter_id.load(Ordering::Relaxed) == parameter_id {
                    return false;
                }
                continue;
            }
            if state != 0 {
                continue;
            }
            if slot
                .state
                .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                continue;
            }
            slot.parameter_id.store(parameter_id, Ordering::Relaxed);
            slot.value_bits.store(value.to_bits(), Ordering::Relaxed);
            slot.state.store(2, Ordering::Release);
            return true;
        }
        false
    }

    pub(crate) fn get(&self, parameter_id: u32) -> Option<f64> {
        let start = Self::start(parameter_id);
        for probe in 0..CAPACITY {
            let slot = &self.slots[(start + probe) & (CAPACITY - 1)];
            if slot.state.load(Ordering::Acquire) == 2
                && slot.parameter_id.load(Ordering::Relaxed) == parameter_id
            {
                let value = f64::from_bits(slot.value_bits.load(Ordering::Acquire));
                return value.is_finite().then_some(value);
            }
        }
        None
    }

    pub(crate) fn visit(&self, mut visit: impl FnMut(u32, f64) -> bool) -> bool {
        for slot in self.slots.iter() {
            if slot.state.load(Ordering::Acquire) != 2 {
                continue;
            }
            let parameter_id = slot.parameter_id.load(Ordering::Relaxed);
            let value = f64::from_bits(slot.value_bits.load(Ordering::Acquire));
            if !value.is_finite() || !visit(parameter_id, value) {
                return false;
            }
        }
        true
    }
}

pub type VisitCallback = unsafe extern "C" fn(*mut std::ffi::c_void, u32, f64) -> bool;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_if_absent_seeds_once_and_never_overwrites() {
        let snapshot = Snapshot::new();
        assert!(snapshot.set_if_absent(401, 0.5), "absent slot is seeded");
        assert_eq!(snapshot.get(401), Some(0.5));
        assert!(
            !snapshot.set_if_absent(401, 0.9),
            "a present value is never overwritten by a later seed"
        );
        assert_eq!(snapshot.get(401), Some(0.5));
        // An explicit set (user edit / project restore) still wins
        // over a previously seeded default.
        assert!(snapshot.set(401, 0.9));
        assert_eq!(snapshot.get(401), Some(0.9));
        assert!(!snapshot.set_if_absent(401, f64::NAN), "non-finite rejected");
        assert_eq!(snapshot.get(401), Some(0.9));
        assert_eq!(snapshot.get(404), None);
    }
}
