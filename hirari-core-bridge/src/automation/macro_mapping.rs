//! Rust-owned mappings from macro controls to plug-in parameter ranges.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

pub(crate) const MAX_MACROS: usize = 128;

/// The whole macro mapping state: target values per macro slot.
struct MacroMappingState {
    target_values: [AtomicU32; MAX_MACROS],
    revision: AtomicU64,
}

impl MacroMappingState {
    fn new() -> Self {
        Self {
            target_values: std::array::from_fn(|_| AtomicU32::new(0.0_f32.to_bits())),
            revision: AtomicU64::new(0),
        }
    }

    fn set_target(&self, index: usize, value: f32) {
        if index < MAX_MACROS && value.is_finite() {
            let bits = value.clamp(0.0, 1.0).to_bits();
            let target = &self.target_values[index];
            if target.load(Ordering::Relaxed) != bits {
                // Publish the mutation token before the value so an optimistic
                // save cannot observe a new value with the previous token.
                self.revision.fetch_add(1, Ordering::Relaxed);
                target.store(bits, Ordering::Relaxed);
            }
        }
    }

    fn revision(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }

    fn target(&self, index: usize) -> f32 {
        self.target_values
            .get(index)
            .map(|value| f32::from_bits(value.load(Ordering::Relaxed)))
            .unwrap_or(0.0)
    }

    fn snapshot(&self) -> [f32; MAX_MACROS] {
        std::array::from_fn(|index| self.target(index))
    }

    fn restore(&self, values: &[f32; MAX_MACROS]) {
        for (index, value) in values.iter().copied().enumerate() {
            self.set_target(index, value);
        }
    }
}

/// Cheap mutation token for native Macro targets. It participates in Core's
/// project revision so autosave and rollback fences observe controller edits.
pub(crate) unsafe fn hirari_macro_control_revision(state: *const c_void) -> u64 {
    unsafe { state.cast::<MacroMappingState>().as_ref() }
        .map_or(0, MacroMappingState::revision)
}

/// Captures every native macro target. The array length is part of the
/// crate-private rollback contract, so project switches cannot silently leave
/// values from the previous document in the realtime store.
pub(crate) unsafe fn hirari_macro_control_snapshot(
    state: *const c_void,
) -> Option<[f32; MAX_MACROS]> {
    unsafe { state.cast::<MacroMappingState>().as_ref() }.map(MacroMappingState::snapshot)
}

/// Restores a previously captured native macro target vector.
pub(crate) unsafe fn hirari_macro_control_restore(
    state: *mut c_void,
    values: &[f32; MAX_MACROS],
) -> bool {
    let Some(state) = (unsafe { state.cast::<MacroMappingState>().as_mut() }) else {
        return false;
    };
    state.restore(values);
    true
}

/// Clears project-scoped macro targets without replacing the store itself.
pub(crate) unsafe fn hirari_macro_control_reset(state: *mut c_void) -> bool {
    hirari_macro_control_restore(state, &[0.0; MAX_MACROS])
}

#[no_mangle]
pub extern "C" fn hirari_macro_mapping_create() -> *mut c_void {
    Box::into_raw(Box::new(MacroMappingState::new())).cast()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_macro_mapping_destroy(state: *mut c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state.cast::<MacroMappingState>()) });
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_macro_control_set_value(
    state: *mut c_void,
    macro_index: u32,
    value: f32,
) {
    if macro_index as usize >= MAX_MACROS {
        return;
    }
    if let Some(state) = unsafe { state.cast::<MacroMappingState>().as_ref() } {
        state.set_target(macro_index as usize, value);
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_macro_control_get_value(
    state: *const c_void,
    macro_index: u32,
) -> f32 {
    if macro_index as usize >= MAX_MACROS {
        return 0.0;
    }
    unsafe { state.cast::<MacroMappingState>().as_ref() }
        .map_or(0.0, |state| state.target(macro_index as usize))
}

#[no_mangle]
pub unsafe extern "C" fn hirari_macro_control_set_midi_target(
    state: *const c_void,
    macro_index: u32,
    value: f32,
) {
    if macro_index as usize >= MAX_MACROS {
        return;
    }
    if let Some(state) = unsafe { state.cast::<MacroMappingState>().as_ref() } {
        state.set_target(macro_index as usize, value);
    }
}
