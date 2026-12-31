

/// The chain node's smoothed gain-reduction amplitude (1.0 = unity), or
/// 1.0 for a missing chain/slot or a processor that publishes none.
#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_gr_amplitude(state: *const c_void, index: u32) -> f32 {
    let Some(host) = (unsafe { host(state.cast_mut()) }) else {
        return 1.0;
    };
    entry_node(host, index).map_or(1.0, |node| node.gain_reduction_amplitude())
}

#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_set_sample_rate(
    state: *mut c_void,
    sample_rate: f64,
    block_size: u32,
) -> bool {
    let Some(host) = (unsafe { host(state) }) else {
        return false;
    };
    // Admission uses the shared rate range: the stored rate is forwarded to
    // every entry's prepare, where the internal nodes already gate on it
    // (falling back to 44.1 kHz) while a sandbox worker would take the rate
    // as-is, so an out-of-range rate would run one chain at two rates.
    if !crate::dsp_limits::is_supported_sample_rate(sample_rate) || block_size == 0 {
        return false;
    }
    let mut guard = inner_ref(host);
    unsafe { begin_mutation(host) };
    guard.sample_rate = sample_rate;
    guard.block_size = block_size;
    for entry in &guard.entries {
        entry.node.prepare(sample_rate, block_size);
    }
    unsafe {
        end_mutation(host);
        publish(host, &guard);
    }
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_reset(state: *mut c_void) {
    let Some(host) = (unsafe { host(state) }) else {
        return;
    };
    let guard = inner_ref(host);
    unsafe { begin_mutation(host) };
    for entry in &guard.entries {
        entry.node.reset();
    }
    unsafe { end_mutation(host) };
}

#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_set_parameter(
    state: *mut c_void,
    index: u32,
    parameter_id: u32,
    value: f32,
) -> bool {
    let Some(host) = (unsafe { host(state) }) else {
        return false;
    };
    if !value.is_finite() {
        return false;
    }
    let Some(node) = entry_node(host, index) else {
        return false;
    };
    let latency_before = node.latency_samples();
    unsafe { begin_mutation(host) };
    node.set_parameter(parameter_id, value.clamp(0.0, 1.0));
    if node.latency_samples() != latency_before {
        let guard = inner_ref(host);
        unsafe { publish(host, &guard) };
    }
    unsafe { end_mutation(host) };
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_parameter(
    state: *const c_void,
    index: u32,
    parameter_id: u32,
) -> f32 {
    let Some(host) = (unsafe { host(state.cast_mut()) }) else {
        return 0.0;
    };
    entry_node(host, index).map_or(0.0, |node| node.parameter(parameter_id))
}

#[no_mangle]
pub unsafe extern "C" fn hirari_effect_chain_parameter_count(
    state: *const c_void,
    index: u32,
) -> u32 {
    let Some(host) = (unsafe { host(state.cast_mut()) }) else {
        return 0;
    };
    entry_node(host, index).map_or(0, |node| node.num_parameters())
}

/// Display name for one sandbox parameter, from the discovery probe cache.
#[path = "../effect_chain_host_ffi.rs"]
mod ffi;
pub use ffi::*;

#[cfg(test)]
#[path = "../effect_chain_host_tests.rs"]
mod effect_chain_host_tests;
