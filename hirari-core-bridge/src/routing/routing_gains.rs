//! Atomic gain and send-state tables used by routing callbacks.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub const MAX_ROUTING_NODES: u32 = 128;
const SLOT_COUNT: usize = MAX_ROUTING_NODES as usize * MAX_ROUTING_NODES as usize;

pub struct RoutingGainState {
    gains: Box<[AtomicU32]>,
    send_gains: Box<[AtomicU32]>,
    send_pre_fader: Box<[AtomicBool]>,
    send_connected: Box<[AtomicBool]>,
}

impl Default for RoutingGainState {
    fn default() -> Self {
        Self::new()
    }
}

impl RoutingGainState {
    pub fn new() -> Self {
        Self {
            gains: (0..SLOT_COUNT)
                .map(|_| AtomicU32::new(0.0_f32.to_bits()))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            send_gains: (0..SLOT_COUNT)
                .map(|_| AtomicU32::new(0.0_f32.to_bits()))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            send_pre_fader: (0..SLOT_COUNT)
                .map(|_| AtomicBool::new(false))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            send_connected: (0..SLOT_COUNT)
                .map(|_| AtomicBool::new(false))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        }
    }

    fn index(source: u32, destination: u32) -> Option<usize> {
        if source >= MAX_ROUTING_NODES || destination >= MAX_ROUTING_NODES {
            None
        } else {
            Some(source as usize * MAX_ROUTING_NODES as usize + destination as usize)
        }
    }

    pub fn reset(&self) {
        for gain in self.gains.iter().chain(self.send_gains.iter()) {
            gain.store(0.0_f32.to_bits(), Ordering::Release);
        }
        for flag in self.send_pre_fader.iter().chain(self.send_connected.iter()) {
            flag.store(false, Ordering::Release);
        }
    }

    pub fn set_route_gain(&self, source: u32, destination: u32, gain: f32) -> bool {
        // Every writer feeding this table admits only the shared route-gain
        // range (the runtime/graph clamp to it, the edit layers reject
        // outside it); an unbounded store would let the fanout kernels
        // amplify by a gain no admission layer accepted.
        if !gain.is_finite() || !(0.0..=2.0).contains(&gain) {
            return false;
        }
        let Some(index) = Self::index(source, destination) else {
            return false;
        };
        self.gains[index].store(gain.to_bits(), Ordering::Release);
        true
    }

    pub fn set_send(&self, source: u32, destination: u32, gain: f32, pre_fader: bool) -> bool {
        if !gain.is_finite() || !(0.0..=2.0).contains(&gain) {
            return false;
        }
        let Some(index) = Self::index(source, destination) else {
            return false;
        };
        self.send_gains[index].store(gain.to_bits(), Ordering::Release);
        self.send_pre_fader[index].store(pre_fader, Ordering::Release);
        self.send_connected[index].store(true, Ordering::Release);
        true
    }

    pub(crate) fn set_send_gain(&self, source: u32, destination: u32, gain: f32) {
        if !gain.is_finite() || !(0.0..=2.0).contains(&gain) {
            return;
        }
        if let Some(index) = Self::index(source, destination) {
            self.send_gains[index].store(gain.to_bits(), Ordering::Release);
        }
    }

    pub fn clear_route(&self, source: u32, destination: u32) -> bool {
        self.set_route_gain(source, destination, 0.0)
    }

    pub fn clear_send(&self, source: u32, destination: u32) -> bool {
        let Some(index) = Self::index(source, destination) else {
            return false;
        };
        self.send_gains[index].store(0.0_f32.to_bits(), Ordering::Release);
        self.send_pre_fader[index].store(false, Ordering::Release);
        self.send_connected[index].store(false, Ordering::Release);
        true
    }

    pub fn route_gain(&self, source: u32, destination: u32) -> f32 {
        Self::index(source, destination)
            .map(|index| f32::from_bits(self.gains[index].load(Ordering::Acquire)))
            .unwrap_or(0.0)
    }

    pub fn send_gain(&self, source: u32, destination: u32) -> f32 {
        Self::index(source, destination)
            .map(|index| f32::from_bits(self.send_gains[index].load(Ordering::Acquire)))
            .unwrap_or(0.0)
    }

    pub fn has_send(&self, source: u32, destination: u32) -> bool {
        Self::index(source, destination)
            .is_some_and(|index| self.send_connected[index].load(Ordering::Acquire))
    }

    pub fn send_is_pre_fader(&self, source: u32, destination: u32) -> bool {
        Self::index(source, destination)
            .is_some_and(|index| self.send_pre_fader[index].load(Ordering::Acquire))
    }
}

pub(crate) unsafe fn state<'a>(handle: *const c_void) -> Option<&'a RoutingGainState> {
    handle.cast::<RoutingGainState>().as_ref()
}

#[no_mangle]
pub extern "C" fn hirari_routing_gains_create() -> *mut c_void {
    Box::into_raw(Box::new(RoutingGainState::new())).cast()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_routing_gains_destroy(handle: *mut c_void) {
    if !handle.is_null() {
        drop(Box::from_raw(handle.cast::<RoutingGainState>()));
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_routing_gains_reset(handle: *const c_void) {
    if let Some(state) = state(handle) {
        state.reset();
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_routing_gains_set_route(
    handle: *const c_void,
    source: u32,
    destination: u32,
    gain: f32,
) -> bool {
    state(handle).is_some_and(|state| state.set_route_gain(source, destination, gain))
}

#[no_mangle]
pub unsafe extern "C" fn hirari_routing_gains_set_send(
    handle: *const c_void,
    source: u32,
    destination: u32,
    gain: f32,
    pre_fader: bool,
) -> bool {
    state(handle).is_some_and(|state| state.set_send(source, destination, gain, pre_fader))
}

#[no_mangle]
pub unsafe extern "C" fn hirari_routing_gains_clear_route(
    handle: *const c_void,
    source: u32,
    destination: u32,
) -> bool {
    state(handle).is_some_and(|state| state.clear_route(source, destination))
}

#[no_mangle]
pub unsafe extern "C" fn hirari_routing_gains_clear_send(
    handle: *const c_void,
    source: u32,
    destination: u32,
) -> bool {
    state(handle).is_some_and(|state| state.clear_send(source, destination))
}

#[no_mangle]
pub unsafe extern "C" fn hirari_routing_gains_route(
    handle: *const c_void,
    source: u32,
    destination: u32,
) -> f32 {
    state(handle).map_or(0.0, |state| state.route_gain(source, destination))
}

/// Decides whether a track contributes to the active render target. Uses only
/// fixed-size stack storage so it is safe on the audio thread.
///
/// Reachability follows BOTH edge kinds: route edges and send edges. A track
/// that feeds a bus purely through a send must count as contributing — with
/// send edges ignored the offline stem render of that bus judged every
/// upstream source unreachable, skipped them entirely, and the bus stem came
/// out silent even though the live mix carried the send.
#[no_mangle]
pub unsafe extern "C" fn hirari_routing_should_process_node(
    handle: *const c_void,
    source: u32,
    offline_target_active: bool,
    offline_target: u32,
    any_solo: bool,
    source_solo: bool,
) -> bool {
    if !offline_target_active {
        return !any_solo || source_solo;
    }
    if offline_target == 0 {
        return true;
    }
    if source == offline_target {
        return true;
    }
    let Some(state) = state(handle) else {
        return false;
    };
    if source >= MAX_ROUTING_NODES || offline_target >= MAX_ROUTING_NODES {
        return false;
    }

    let mut queue = [0_u32; MAX_ROUTING_NODES as usize];
    let mut visited = [false; MAX_ROUTING_NODES as usize];
    let (mut head, mut tail) = (0_usize, 1_usize);
    queue[0] = source;
    visited[source as usize] = true;
    while head < tail {
        let current = queue[head];
        head += 1;
        for candidate in 0..MAX_ROUTING_NODES {
            let index = candidate as usize;
            let routes = state.route_gain(current, candidate) > 0.0;
            let sends =
                state.has_send(current, candidate) && state.send_gain(current, candidate) > 0.0;
            if (!routes && !sends) || visited[index] {
                continue;
            }
            if candidate == offline_target {
                return true;
            }
            visited[index] = true;
            queue[tail] = candidate;
            tail += 1;
        }
    }
    false
}

/// Solo-in-place eligibility for the live path: a node may process
/// when it is soloed, when it feeds a soloed node (upstream
/// contributor through route or send edges), or when a soloed node
/// feeds it (downstream return/bus the soloed source sends into).
/// Without this closure, soloing a vocal kills its reverb return
/// (not itself soloed) and soloing a bus silences every source
/// feeding it. Fixed-size stack storage only, like the offline
/// reachability walk above. An empty solo set admits every node.
///
/// # Safety
/// `solo_nodes` must be valid for reads of `solo_count` entries when
/// `solo_count > 0`.
#[no_mangle]
pub unsafe extern "C" fn hirari_routing_solo_eligible(
    handle: *const c_void,
    source: u32,
    solo_nodes: *const u32,
    solo_count: usize,
) -> bool {
    if solo_count == 0 {
        return true;
    }
    let Some(state) = state(handle) else {
        return false;
    };
    if source >= MAX_ROUTING_NODES || solo_nodes.is_null() {
        return false;
    }
    let mut solo = [false; MAX_ROUTING_NODES as usize];
    for index in 0..solo_count {
        let id = unsafe { *solo_nodes.add(index) };
        if id < MAX_ROUTING_NODES {
            solo[id as usize] = true;
        }
    }
    if solo[source as usize] {
        return true;
    }
    let edge = |from: u32, to: u32| -> bool {
        state.route_gain(from, to) > 0.0
            || (state.has_send(from, to) && state.send_gain(from, to) > 0.0)
    };
    // Upstream: does `source` reach any soloed node following edges?
    {
        let mut queue = [0_u32; MAX_ROUTING_NODES as usize];
        let mut visited = [false; MAX_ROUTING_NODES as usize];
        let (mut head, mut tail) = (0_usize, 1_usize);
        queue[0] = source;
        visited[source as usize] = true;
        while head < tail {
            let current = queue[head];
            head += 1;
            for candidate in 0..MAX_ROUTING_NODES {
                let index = candidate as usize;
                if visited[index] || !edge(current, candidate) {
                    continue;
                }
                if solo[index] {
                    return true;
                }
                visited[index] = true;
                queue[tail] = candidate;
                tail += 1;
            }
        }
    }
    // Downstream: can any soloed node reach `source` following edges?
    {
        let mut queue = [0_u32; MAX_ROUTING_NODES as usize];
        let mut visited = [false; MAX_ROUTING_NODES as usize];
        let (mut head, mut tail) = (0_usize, 0_usize);
        for node in 0..MAX_ROUTING_NODES {
            if solo[node as usize] {
                queue[tail] = node;
                tail += 1;
                visited[node as usize] = true;
            }
        }
        while head < tail {
            let current = queue[head];
            head += 1;
            for candidate in 0..MAX_ROUTING_NODES {
                let index = candidate as usize;
                if visited[index] || !edge(current, candidate) {
                    continue;
                }
                if candidate == source {
                    return true;
                }
                visited[index] = true;
                queue[tail] = candidate;
                tail += 1;
            }
        }
    }
    false
}

#[no_mangle]
pub unsafe extern "C" fn hirari_routing_gains_send(
    handle: *const c_void,
    source: u32,
    destination: u32,
) -> f32 {
    state(handle).map_or(0.0, |state| state.send_gain(source, destination))
}

#[no_mangle]
pub unsafe extern "C" fn hirari_routing_gains_has_send(
    handle: *const c_void,
    source: u32,
    destination: u32,
) -> bool {
    state(handle).is_some_and(|state| state.has_send(source, destination))
}

#[no_mangle]
pub unsafe extern "C" fn hirari_routing_gains_send_pre_fader(
    handle: *const c_void,
    source: u32,
    destination: u32,
) -> bool {
    state(handle).is_some_and(|state| state.send_is_pre_fader(source, destination))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_and_send_gains_have_independent_atomic_tables() {
        let state = RoutingGainState::new();
        assert!(state.set_route_gain(4, 9, 0.75));
        assert!(state.set_send(4, 9, 0.25, true));
        assert_eq!(state.route_gain(4, 9), 0.75);
        assert_eq!(state.send_gain(4, 9), 0.25);
        assert!(state.has_send(4, 9));
        assert!(state.send_is_pre_fader(4, 9));
        assert!(state.clear_send(4, 9));
        assert!(!state.has_send(4, 9));
        assert_eq!(state.send_gain(4, 9), 0.0);
        assert_eq!(state.route_gain(4, 9), 0.75);
    }

    #[test]
    fn reset_and_bounds_are_explicit() {
        let state = RoutingGainState::new();
        assert!(!state.set_route_gain(128, 0, 1.0));
        assert!(!state.set_send(0, 128, 1.0, false));
        assert!(state.set_route_gain(0, 1, 0.5));
        assert!(state.set_send(0, 1, 0.25, false));
        state.reset();
        assert_eq!(state.route_gain(0, 1), 0.0);
        assert_eq!(state.send_gain(0, 1), 0.0);
        assert!(!state.has_send(0, 1));
    }

    #[test]
    fn solo_eligible_follows_route_and_send_edges_both_ways() {
        let handle = super::hirari_routing_gains_create();
        assert!(!handle.is_null());
        unsafe {
            // Graph: 1 -route-> 2 (bus), 1 -send-> 3 (verb return),
            // 5 -route-> 3, 4 isolated.
            assert!(super::hirari_routing_gains_set_route(handle, 1, 2, 0.8));
            assert!(super::hirari_routing_gains_set_send(
                handle, 1, 3, 0.5, false
            ));
            assert!(super::hirari_routing_gains_set_route(handle, 5, 3, 0.7));
            let eligible = |source: u32, solo: &[u32]| {
                super::hirari_routing_solo_eligible(handle, source, solo.as_ptr(), solo.len())
            };
            // Bus soloed: its contributor 1 is eligible; the verb
            // return 3 (fed only by non-soloed tracks) is not.
            assert!(eligible(2, &[2]));
            assert!(eligible(1, &[2]));
            assert!(!eligible(3, &[2]));
            assert!(!eligible(5, &[2]));
            assert!(!eligible(4, &[2]));
            // Vocal soloed: downstream bus 2 and verb return 3 are
            // eligible; 5 feeds the return but not the soloed track.
            assert!(eligible(1, &[1]));
            assert!(eligible(2, &[1]));
            assert!(eligible(3, &[1]));
            assert!(!eligible(5, &[1]));
            assert!(!eligible(4, &[1]));
            // No solo: everything is eligible.
            assert!(eligible(4, &[]));
            super::hirari_routing_gains_destroy(handle);
        }
    }

    #[test]
    fn out_of_range_nodes_read_as_absent_through_the_ffi() {
        let handle = super::hirari_routing_gains_create();
        assert!(!handle.is_null());
        unsafe {
            assert_eq!(super::hirari_routing_gains_route(handle, 0, 1), 0.0);
            assert_eq!(super::hirari_routing_gains_route(handle, 128, 0), 0.0);
            assert_eq!(super::hirari_routing_gains_route(handle, 0, u32::MAX), 0.0);
            assert_eq!(super::hirari_routing_gains_send(handle, 128, 128), 0.0);
            assert!(!super::hirari_routing_gains_has_send(handle, 128, 0));
            assert!(!super::hirari_routing_gains_send_pre_fader(handle, 0, 128));
            super::hirari_routing_gains_destroy(handle);
        }
    }

    #[test]
    fn route_and_send_gains_use_the_shared_range() {
        let state = RoutingGainState::new();
        for accepted in [0.0, 0.25, 1.0, 2.0] {
            assert!(state.set_route_gain(4, 9, accepted), "{accepted} must be admitted");
            assert_eq!(state.route_gain(4, 9), accepted);
            assert!(state.set_send(4, 9, accepted, true), "{accepted} must be admitted");
            assert_eq!(state.send_gain(4, 9), accepted);
        }
        assert!(state.set_route_gain(4, 9, 0.75));
        assert!(state.set_send(4, 9, 0.25, false));
        for rejected in [-1.0, -0.1, 2.001, 100.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(!state.set_route_gain(4, 9, rejected), "{rejected} must be refused");
            assert!(!state.set_send(4, 9, rejected, true), "{rejected} must be refused");
            state.set_send_gain(4, 9, rejected);
        }
        assert_eq!(state.route_gain(4, 9), 0.75, "a refused gain must leave the stored route untouched");
        assert_eq!(state.send_gain(4, 9), 0.25, "a refused gain must leave the stored send untouched");
        assert!(state.has_send(4, 9));
        assert!(!state.send_is_pre_fader(4, 9), "a refused send must not flip the tap point");

        // The FFI entrances apply the same gate as the Rust setters.
        let handle = super::hirari_routing_gains_create();
        assert!(!handle.is_null());
        unsafe {
            assert!(super::hirari_routing_gains_set_route(handle, 1, 2, 2.0));
            assert!(!super::hirari_routing_gains_set_route(handle, 1, 2, 2.5));
            assert_eq!(super::hirari_routing_gains_route(handle, 1, 2), 2.0);
            assert!(!super::hirari_routing_gains_set_send(handle, 1, 2, f32::NAN, true));
            assert!(!super::hirari_routing_gains_has_send(handle, 1, 2));
            super::hirari_routing_gains_destroy(handle);
        }
    }
}
