//! Send-path delay-compensation block, split out of routing_graph_pdc.rs.
use super::*;

pub(crate) struct SendPdcDelayState {
    requested: AtomicU32,
    left: Box<[f32]>,
    right: Box<[f32]>,
    write: usize,
    valid_samples: u32,
    active: u32,
    previous: u32,
    transition_remaining: u32,
}

#[no_mangle]
pub extern "C" fn hirari_send_pdc_create() -> *mut std::ffi::c_void {
    let state = SendPdcDelayState {
        requested: AtomicU32::new(0),
        left: vec![0.0; SEND_PDC_CAPACITY].into_boxed_slice(),
        right: vec![0.0; SEND_PDC_CAPACITY].into_boxed_slice(),
        write: 0,
        valid_samples: 0,
        active: 0,
        previous: 0,
        transition_remaining: 0,
    };
    Box::into_raw(Box::new(state)).cast()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_send_pdc_destroy(handle: *mut std::ffi::c_void) {
    if !handle.is_null() {
        drop(Box::from_raw(handle.cast::<SendPdcDelayState>()));
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_send_pdc_set_delay(
    handle: *mut std::ffi::c_void,
    samples: u32,
) -> bool {
    if handle.is_null() {
        return false;
    }
    (*std::ptr::addr_of!((*handle.cast::<SendPdcDelayState>()).requested))
        .store(samples.min(SEND_PDC_MAX_DELAY), Ordering::Release);
    true
}

pub(crate) unsafe fn send_pdc_read(state: *mut SendPdcDelayState, delay: u32, right: bool) -> f32 {
    if delay == 0 || delay > (*state).valid_samples {
        return 0.0;
    }
    let read_index = ((*state).write + SEND_PDC_CAPACITY - delay as usize) % SEND_PDC_CAPACITY;
    let channel = if right {
        (*state).right.as_ptr()
    } else {
        (*state).left.as_ptr()
    };
    *channel.add(read_index)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_send_pdc_process(
    handle: *mut std::ffi::c_void,
    input_left: *const f32,
    input_right: *const f32,
    output_left: *mut f32,
    output_right: *mut f32,
    frames: u32,
    additional_delay: u32,
    input_gain: f32,
) -> bool {
    if handle.is_null()
        || input_left.is_null()
        || input_right.is_null()
        || output_left.is_null()
        || output_right.is_null()
        || frames == 0
        || frames > SEND_PDC_MAX_DELAY
    {
        return false;
    }
    let state = handle.cast::<SendPdcDelayState>();

    let pdc_delay = (*state).requested.load(Ordering::Acquire);
    let manual_delay = additional_delay.min(SEND_PDC_MAX_DELAY);
    let requested = if pdc_delay > SEND_PDC_MAX_DELAY - manual_delay {
        SEND_PDC_MAX_DELAY
    } else {
        pdc_delay + manual_delay
    };
    if requested != (*state).active {
        (*state).previous = (*state).active;
        (*state).active = requested;
        (*state).transition_remaining = 64;
    }
    let gain = if input_gain.is_finite() {
        input_gain.clamp(0.0, 2.0)
    } else {
        0.0
    };
    for index in 0..frames as usize {
        let sample_left = *input_left.add(index);
        let sample_right = *input_right.add(index);
        let in_left = if sample_left.is_finite() {
            sample_left * gain
        } else {
            0.0
        };
        let in_right = if sample_right.is_finite() {
            sample_right * gain
        } else {
            0.0
        };
        let old_left = if (*state).previous == 0 {
            in_left
        } else {
            send_pdc_read(state, (*state).previous, false)
        };
        let old_right = if (*state).previous == 0 {
            in_right
        } else {
            send_pdc_read(state, (*state).previous, true)
        };
        let new_left = if (*state).active == 0 {
            in_left
        } else {
            send_pdc_read(state, (*state).active, false)
        };
        let new_right = if (*state).active == 0 {
            in_right
        } else {
            send_pdc_read(state, (*state).active, true)
        };
        if (*state).transition_remaining > 0 {
            let progress = (64 - (*state).transition_remaining) as f32 / 63.0;
            output_left
                .add(index)
                .write(old_left + (new_left - old_left) * progress);
            output_right
                .add(index)
                .write(old_right + (new_right - old_right) * progress);
            (*state).transition_remaining -= 1;
        } else {
            output_left.add(index).write(new_left);
            output_right.add(index).write(new_right);
        }
        (*state)
            .left
            .as_mut_ptr()
            .add((*state).write)
            .write(in_left);
        (*state)
            .right
            .as_mut_ptr()
            .add((*state).write)
            .write(in_right);
        (*state).write = ((*state).write + 1) % SEND_PDC_CAPACITY;
        (*state).valid_samples = ((*state).valid_samples + 1).min((SEND_PDC_CAPACITY - 1) as u32);
    }
    true
}

/// Point-in-time copy of one send-PDC kernel: the delay parameters, ring
/// cursors and both ring contents. Freezing reads it to seed freeze-local
/// kernels and to prove live histories stayed byte-identical across an
/// offline render; equality is exact (rings only ever hold sanitized finite
/// samples times a clamped finite gain).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SendPdcKernelSnapshot {
    pub requested: u32,
    pub active: u32,
    pub previous: u32,
    pub transition_remaining: u32,
    pub write: usize,
    pub valid_samples: u32,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

/// Copies one kernel's full state.
///
/// # Safety
/// `handle` must be a live kernel from [`hirari_send_pdc_create`] and no
/// thread may process or destroy it concurrently (the realtime reader guard
/// or the freeze pin provides that exclusion).
pub(crate) unsafe fn send_pdc_kernel_snapshot(
    handle: *mut std::ffi::c_void,
) -> Option<SendPdcKernelSnapshot> {
    if handle.is_null() {
        return None;
    }
    let state = handle.cast::<SendPdcDelayState>();
    Some(SendPdcKernelSnapshot {
        requested: (*state).requested.load(Ordering::Acquire),
        active: (*state).active,
        previous: (*state).previous,
        transition_remaining: (*state).transition_remaining,
        write: (*state).write,
        valid_samples: (*state).valid_samples,
        left: (*state).left.to_vec(),
        right: (*state).right.to_vec(),
    })
}

/// Seeds a fresh freeze-local kernel settled at `requested_pdc + manual_delay`
/// (the same saturating total [`hirari_send_pdc_process`] computes per call):
/// `active == previous == total` and no transition in flight, so the first
/// freeze block already carries the live-compensated delay instead of the
/// 64-sample dry-to-delayed crossfade a freshly created kernel would run.
/// Rings stay zeroed — the freeze-from-playhead-zero history, matching the
/// participant reset the freeze render performs; pre-freeze live ring
/// contents (audio at unrelated timeline positions) never enter a snapshot.
///
/// # Safety
/// `handle` must be an exclusively owned, freshly created kernel that no
/// other thread processes concurrently.
pub(crate) unsafe fn send_pdc_seed_settled(
    handle: *mut std::ffi::c_void,
    requested_pdc: u32,
    manual_delay: u32,
) {
    if handle.is_null() {
        return;
    }
    let state = handle.cast::<SendPdcDelayState>();
    let pdc_delay = requested_pdc.min(SEND_PDC_MAX_DELAY);
    let manual = manual_delay.min(SEND_PDC_MAX_DELAY);
    let settled = if pdc_delay > SEND_PDC_MAX_DELAY - manual {
        SEND_PDC_MAX_DELAY
    } else {
        pdc_delay + manual
    };
    (*state).requested.store(pdc_delay, Ordering::Release);
    (*state).active = settled;
    (*state).previous = settled;
    (*state).transition_remaining = 0;
}

/// Compiles the active engine's signal and processing-dependency edges into
/// the same ascending-node deterministic order used by its realtime publisher.
/// `edge_pairs` is a packed `[source, destination, ...]` array. Returns
/// `usize::MAX` for invalid input or a cycle; an empty graph succeeds with 0.
#[no_mangle]
pub unsafe extern "C" fn hirari_compile_routing_order(
    edge_pairs: *const u32,
    edge_count: usize,
    output: *mut u32,
    output_capacity: usize,
) -> usize {
    const MAX_NODES: usize = 128;
    if output.is_null() || output_capacity < MAX_NODES || (edge_count > 0 && edge_pairs.is_null()) {
        return usize::MAX;
    }
    let Some(edge_values) = edge_count.checked_mul(2) else {
        return usize::MAX;
    };
    let edges = if edge_values == 0 {
        &[][..]
    } else {
        std::slice::from_raw_parts(edge_pairs, edge_values)
    };
    let mut active = [false; MAX_NODES];
    let mut indegree = [0_u16; MAX_NODES];
    for edge in edges.chunks_exact(2) {
        let source = edge[0] as usize;
        let destination = edge[1] as usize;
        if source >= MAX_NODES || destination >= MAX_NODES || source == destination {
            return usize::MAX;
        }
        active[source] = true;
        active[destination] = true;
        let Some(next) = indegree[destination].checked_add(1) else {
            return usize::MAX;
        };
        indegree[destination] = next;
    }

    let active_count = active.iter().filter(|node| **node).count();
    let mut emitted = [false; MAX_NODES];
    let mut order = [0_u32; MAX_NODES];
    let mut order_count = 0;
    while order_count < active_count {
        let Some(next) =
            (0..MAX_NODES).find(|&node| active[node] && !emitted[node] && indegree[node] == 0)
        else {
            return usize::MAX;
        };
        emitted[next] = true;
        order[order_count] = next as u32;
        order_count += 1;
        for edge in edges.chunks_exact(2) {
            if edge[0] as usize == next {
                let destination = edge[1] as usize;
                let Some(next_degree) = indegree[destination].checked_sub(1) else {
                    return usize::MAX;
                };
                indegree[destination] = next_degree;
            }
        }
    }
    std::slice::from_raw_parts_mut(output, order_count).copy_from_slice(&order[..order_count]);
    order_count
}

#[no_mangle]
pub unsafe extern "C" fn hirari_routing_would_create_cycle(
    edge_pairs: *const u32,
    edge_count: usize,
    source: u32,
    destination: u32,
) -> bool {
    const MAX_NODES: usize = 128;
    if source as usize >= MAX_NODES
        || destination as usize >= MAX_NODES
        || source == destination
        || (edge_count > 0 && edge_pairs.is_null())
    {
        return true;
    }
    let Some(edge_values) = edge_count.checked_mul(2) else {
        return true;
    };
    let edges = if edge_values == 0 {
        &[][..]
    } else {
        std::slice::from_raw_parts(edge_pairs, edge_values)
    };
    let mut visited = [false; MAX_NODES];
    let mut stack = [0_u32; MAX_NODES];
    let mut stack_len = 1;
    stack[0] = destination;
    visited[destination as usize] = true;
    while stack_len > 0 {
        stack_len -= 1;
        let node = stack[stack_len];
        if node == source {
            return true;
        }
        for edge in edges.chunks_exact(2) {
            if edge[0] != node || edge[1] as usize >= MAX_NODES {
                continue;
            }
            let next = edge[1] as usize;
            if next == source as usize {
                return true;
            }
            if !visited[next] {
                visited[next] = true;
                stack[stack_len] = edge[1];
                stack_len += 1;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeded_kernel(requested_pdc: u32, manual_delay: u32) -> *mut std::ffi::c_void {
        let handle = hirari_send_pdc_create();
        assert!(!handle.is_null());
        unsafe { send_pdc_seed_settled(handle, requested_pdc, manual_delay) };
        handle
    }

    fn process(
        handle: *mut std::ffi::c_void,
        input_left: &[f32],
        input_right: &[f32],
        additional_delay: u32,
        gain: f32,
    ) -> (Vec<f32>, Vec<f32>) {
        let mut output_left = vec![0.0; input_left.len()];
        let mut output_right = vec![0.0; input_right.len()];
        assert!(unsafe {
            hirari_send_pdc_process(
                handle,
                input_left.as_ptr(),
                input_right.as_ptr(),
                output_left.as_mut_ptr(),
                output_right.as_mut_ptr(),
                input_left.len() as u32,
                additional_delay,
                gain,
            )
        });
        (output_left, output_right)
    }

    #[test]
    fn settled_seed_delays_by_requested_plus_manual_sample_exact() {
        // Total delay 8 = requested PDC 5 + manual (source track) delay 3.
        // A settled live kernel outputs input[t-8]*gain (silence before);
        // the freeze-local seed must match that exactly, with no dry
        // crossfade leak in the first 64 samples a fresh kernel would run.
        let handle = seeded_kernel(5, 3);
        let input_left: Vec<f32> = (0..64).map(|t| t as f32 * 0.01 - 0.3).collect();
        let input_right: Vec<f32> = (0..64).map(|t| 0.25 - t as f32 * 0.005).collect();
        let (left, right) = process(handle, &input_left, &input_right, 3, 0.5);
        for t in 0..64 {
            let expected_left = if t >= 8 { input_left[t - 8] * 0.5 } else { 0.0 };
            let expected_right = if t >= 8 {
                input_right[t - 8] * 0.5
            } else {
                0.0
            };
            assert_eq!(left[t], expected_left, "left at {t}");
            assert_eq!(right[t], expected_right, "right at {t}");
        }
        unsafe { hirari_send_pdc_destroy(handle) };
    }

    #[test]
    fn settled_seed_is_chunking_invariant() {
        // The freeze fanout advances kernels in sub-chunk cadence; the
        // result must equal one-shot processing sample for sample.
        let input_left: Vec<f32> = (0..256).map(|t| ((t * 37) % 11) as f32 * 0.05 - 0.2).collect();
        let input_right: Vec<f32> =
            (0..256).map(|t| 0.2 - ((t * 53) % 7) as f32 * 0.03).collect();
        let whole = seeded_kernel(13, 4);
        let (whole_left, whole_right) = process(whole, &input_left, &input_right, 4, 1.25);
        unsafe { hirari_send_pdc_destroy(whole) };

        let chunked = seeded_kernel(13, 4);
        let mut chunked_left = Vec::new();
        let mut chunked_right = Vec::new();
        let mut offset = 0;
        for chunk in [1usize, 7, 13, 64, 171] {
            let (left, right) = process(
                chunked,
                &input_left[offset..offset + chunk],
                &input_right[offset..offset + chunk],
                4,
                1.25,
            );
            chunked_left.extend(left);
            chunked_right.extend(right);
            offset += chunk;
        }
        assert_eq!(offset, 256);
        unsafe { hirari_send_pdc_destroy(chunked) };
        assert_eq!(chunked_left, whole_left);
        assert_eq!(chunked_right, whole_right);
    }

    #[test]
    fn manual_delay_change_after_settling_transitions_like_live() {
        // Automation can move the source track's manual delay mid-render:
        // passing the new additional delay must trigger the same 64-sample
        // crossfade the live kernel runs, not a hard jump.
        let handle = seeded_kernel(4, 0);
        let silence = [0.0f32; 32];
        let _ = process(handle, &silence, &silence, 0, 1.0);
        let impulse = [1.0f32; 64];
        let (left, _) = process(handle, &impulse, &impulse, 2, 1.0);
        // Delay moved 4 -> 6: output crossfades from in[t-4] to in[t-6];
        // with a constant input both taps read 1.0 once the ring has filled
        // past the new delay, and the first samples still read the
        // pre-change silence history shifted by the old tap blend.
        assert_eq!(left[0], 0.0);
        assert_eq!(left[63], 1.0);
        let snapshot = unsafe { send_pdc_kernel_snapshot(handle) }.expect("live kernel");
        assert_eq!(snapshot.requested, 4);
        assert_eq!(snapshot.active, 6);
        assert_eq!(snapshot.previous, 4);
        assert_eq!(snapshot.transition_remaining, 0);
        unsafe { hirari_send_pdc_destroy(handle) };
    }

    #[test]
    fn snapshot_copies_params_and_rings() {
        let handle = seeded_kernel(2, 1);
        let input = [0.5f32, -0.25, 0.125];
        let _ = process(handle, &input, &input, 1, 2.0);
        let snapshot = unsafe { send_pdc_kernel_snapshot(handle) }.expect("live kernel");
        assert_eq!(snapshot.requested, 2);
        assert_eq!(snapshot.active, 3);
        assert_eq!(snapshot.previous, 3);
        assert_eq!(snapshot.transition_remaining, 0);
        assert_eq!(snapshot.write, 3);
        assert_eq!(snapshot.valid_samples, 3);
        // Ring holds gain-scaled input (gain 2.0 is the kernel clamp edge).
        assert_eq!(&snapshot.left[..3], &[1.0, -0.5, 0.25]);
        assert_eq!(&snapshot.right[..3], &[1.0, -0.5, 0.25]);
        assert!(unsafe { send_pdc_kernel_snapshot(std::ptr::null_mut()) }.is_none());
        unsafe { hirari_send_pdc_destroy(handle) };
    }
}
