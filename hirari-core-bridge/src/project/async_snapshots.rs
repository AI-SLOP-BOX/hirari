//! Rust-owned request state for asynchronous UI snapshots.
//!
//! The native engine still gathers its own live track data through callbacks;
//! request identity, cancellation, worker lifetime, and result publication are
//! coordinated here so they cannot race with polling or engine-handle release.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;

type ComputeLayout = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> bool;
type ReadLayout =
    unsafe extern "C" fn(*mut c_void, *mut u64, *mut u64, *mut *const u8, *mut usize) -> bool;
type DestroyObject = unsafe extern "C" fn(*mut c_void);
type SetCancelled = unsafe extern "C" fn(*mut c_void);
type IsCancelled = unsafe extern "C" fn(*const c_void) -> bool;
type VisitBytes = unsafe extern "C" fn(*mut c_void, *const u8, usize);
type VisitWaveform = unsafe extern "C" fn(*mut c_void, *const f32, usize);

struct ActiveLayout {
    context: usize,
    cancel: SetCancelled,
    owner: u64,
}

#[derive(Default)]
struct LayoutState {
    active: HashMap<u64, ActiveLayout>,
    results: HashMap<u64, (u64, String)>,
    released_owners: HashSet<u64>,
    // No `finished` set: completion is published by removing the request
    // from `active` and (unless the owner was released) inserting into
    // `results` under this same lock, which poll/cancel already consult.
    // A previous insert-only `finished` set and its never-waited-on
    // completion Condvar grew one id per save/autosave forever (nothing
    // in production or test code ever read them), so both were dropped.
}

#[derive(Default)]
struct WaveformState {
    pending: HashSet<u64>,
    results: HashMap<u64, Vec<f32>>,
    /// Insertion order of `results`, for FIFO eviction past the cap.
    result_order: std::collections::VecDeque<u64>,
}

/// Bounds on waveform work: each queued snapshot spawns a thread and
/// retains its peak buffer until polled, so an unbounded queue let a
/// polling stall turn into unbounded threads and memory. Queue-full
/// rejects with id 0, which callers already treat as "unavailable".
const MAX_WAVEFORM_PENDING: usize = 8;
const MAX_WAVEFORM_RESULTS: usize = 64;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static LAYOUTS: OnceLock<Mutex<LayoutState>> = OnceLock::new();
static WAVEFORMS: OnceLock<Mutex<WaveformState>> = OnceLock::new();

fn layouts() -> &'static Mutex<LayoutState> {
    LAYOUTS.get_or_init(|| Mutex::new(LayoutState::default()))
}

fn waveforms() -> &'static Mutex<WaveformState> {
    WAVEFORMS.get_or_init(|| Mutex::new(WaveformState::default()))
}

fn next_id() -> u64 {
    loop {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        if id != 0 {
            return id;
        }
    }
}

struct ContextGuard {
    context: usize,
    destroy: DestroyObject,
}

impl Drop for ContextGuard {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.context as *mut c_void) };
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_layout_snapshot_request(
    owner: u64,
    context: *mut c_void,
    compute: Option<ComputeLayout>,
    read: Option<ReadLayout>,
    destroy_result: Option<DestroyObject>,
    destroy_context: Option<DestroyObject>,
    set_cancelled: Option<SetCancelled>,
    is_cancelled: Option<IsCancelled>,
) -> u64 {
    let Some(destroy_context) = destroy_context else {
        return 0;
    };
    if context.is_null() {
        return 0;
    }
    let (Some(compute), Some(read), Some(destroy_result), Some(set_cancelled), Some(is_cancelled)) =
        (compute, read, destroy_result, set_cancelled, is_cancelled)
    else {
        unsafe { destroy_context(context) };
        return 0;
    };
    if owner == 0 {
        unsafe { destroy_context(context) };
        return 0;
    }
    let id = next_id();
    let context_id = context as usize;
    {
        let mut state = layouts().lock().unwrap_or_else(|e| e.into_inner());
        if state.released_owners.contains(&owner)
            || state.active.values().any(|active| active.owner == owner)
            || state
                .results
                .values()
                .any(|(result_owner, _)| *result_owner == owner)
        {
            unsafe { destroy_context(context) };
            return 0;
        }
        state.active.insert(
            id,
            ActiveLayout {
                context: context_id,
                cancel: set_cancelled,
                owner,
            },
        );
    }
    let worker = thread::Builder::new()
        .name("hirari-layout-snapshot".into())
        .spawn(move || {
            let _context = ContextGuard {
                context: context_id,
                destroy: destroy_context,
            };
            let mut native_result = std::ptr::null_mut();
            let mut serialized = None;
            if unsafe { compute(context_id as *mut c_void, &mut native_result) }
                && !native_result.is_null()
            {
                let mut before = 0;
                let mut after = 0;
                let mut data = std::ptr::null();
                let mut length = 0;
                if unsafe {
                    read(
                        native_result,
                        &mut before,
                        &mut after,
                        &mut data,
                        &mut length,
                    )
                } && (length == 0 || !data.is_null())
                {
                    let bytes = if length == 0 {
                        &[]
                    } else {
                        unsafe { std::slice::from_raw_parts(data, length) }
                    };
                    serialized = Some((before, after, String::from_utf8_lossy(bytes).into_owned()));
                }
            }
            if !native_result.is_null() {
                unsafe { destroy_result(native_result) };
            }
            let mut state = layouts().lock().unwrap_or_else(|e| e.into_inner());
            let active = state.active.remove(&id);
            let cancelled = unsafe { is_cancelled(context_id as *const c_void) };
            let result = if cancelled {
                "CANCELLED".to_owned()
            } else if serialized.is_none() {
                "STALE".to_owned()
            } else {
                let (before, after, layout) = serialized.unwrap();
                if before == after && !layout.is_empty() {
                    format!("READY {after}\n{layout}")
                } else {
                    "STALE".to_owned()
                }
            };
            if let Some(active) = active {
                if !state.released_owners.remove(&active.owner) {
                    state.results.insert(id, (active.owner, result));
                }
            }
        });
    if worker.is_err() {
        let mut state = layouts().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(active) = state.active.remove(&id) {
            unsafe { destroy_context(active.context as *mut c_void) };
        }
        return 0;
    }
    id
}

#[no_mangle]
pub unsafe extern "C" fn hirari_layout_snapshot_poll(
    id: u64,
    owner: u64,
    context: *mut c_void,
    visit: Option<VisitBytes>,
) -> u8 {
    let Some(visit) = visit else { return 2 };
    let mut state = layouts().lock().unwrap_or_else(|e| e.into_inner());
    if let Some((result_owner, _)) = state.results.get(&id) {
        if *result_owner == owner {
            let result = state.results.remove(&id).unwrap().1;
            unsafe { visit(context, result.as_ptr(), result.len()) };
            return 1;
        }
    }
    if state
        .active
        .get(&id)
        .is_some_and(|active| active.owner == owner)
    {
        0
    } else {
        2
    }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_layout_snapshot_cancel(id: u64, owner: u64) -> bool {
    let mut state = layouts().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(active) = state.active.get(&id).filter(|active| active.owner == owner) {
        unsafe { (active.cancel)(active.context as *mut c_void) };
        return true;
    }
    state
        .results
        .get(&id)
        .is_some_and(|(result_owner, _)| *result_owner == owner)
        && state.results.remove(&id).is_some()
}

#[no_mangle]
pub extern "C" fn hirari_layout_snapshot_owner_create() -> u64 {
    next_id()
}

pub(crate) fn queue_waveform_snapshot(compute: impl FnOnce() -> Vec<f32> + Send + 'static) -> u64 {
    let id = next_id();
    {
        let mut state = waveforms().lock().unwrap_or_else(|e| e.into_inner());
        if state.pending.len() >= MAX_WAVEFORM_PENDING {
            return 0;
        }
        state.pending.insert(id);
    }
    let worker = thread::Builder::new()
        .name("hirari-waveform-snapshot".into())
        .spawn(move || {
            let samples = compute();
            let mut state = waveforms().lock().unwrap_or_else(|e| e.into_inner());
            state.pending.remove(&id);
            if !state.results.contains_key(&id) {
                state.result_order.push_back(id);
                state.results.insert(id, samples);
                while state.results.len() > MAX_WAVEFORM_RESULTS {
                    let Some(oldest) = state.result_order.pop_front() else {
                        break;
                    };
                    if oldest != id {
                        state.results.remove(&oldest);
                    }
                }
            }
        });
    if worker.is_err() {
        waveforms()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending
            .remove(&id);
        return 0;
    }
    id
}

#[no_mangle]
pub unsafe extern "C" fn hirari_waveform_snapshot_poll(
    id: u64,
    context: *mut c_void,
    visit: Option<VisitWaveform>,
) -> bool {
    let Some(visit) = visit else { return false };
    let mut state = waveforms().lock().unwrap_or_else(|e| e.into_inner());
    let Some(samples) = state.results.remove(&id) else {
        return false;
    };
    state.result_order.retain(|queued| *queued != id);
    unsafe { visit(context, samples.as_ptr(), samples.len()) };
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_waveform_snapshot_pending(id: u64) -> bool {
    waveforms()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .pending
        .contains(&id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    #[test]
    fn waveform_queue_rejects_beyond_the_pending_cap_and_recovers() {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let mut ids = Vec::new();
        // Other tests share the global queue; retry until our blocked
        // workers own every slot (theirs drain quickly).
        let fill_deadline = Instant::now() + Duration::from_secs(10);
        while ids.len() < MAX_WAVEFORM_PENDING {
            let gate = Arc::clone(&gate);
            let id = queue_waveform_snapshot(move || {
                let (lock, ready) = &*gate;
                let mut open = lock.lock().unwrap();
                while !*open {
                    open = ready.wait(open).unwrap();
                }
                vec![1.0, 2.0]
            });
            if id != 0 {
                ids.push(id);
            } else {
                assert!(Instant::now() < fill_deadline, "queue must drain slots");
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        assert_eq!(
            queue_waveform_snapshot(|| vec![9.0]),
            0,
            "a full queue must reject instead of spawning unbounded work"
        );

        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        let deadline = Instant::now() + Duration::from_secs(10);
        while ids
            .iter()
            .any(|id| unsafe { hirari_waveform_snapshot_pending(*id) })
        {
            assert!(Instant::now() < deadline, "waveform workers must finish");
            std::thread::sleep(Duration::from_millis(1));
        }

        unsafe extern "C" fn collect(context: *mut c_void, samples: *const f32, count: usize) {
            if samples.is_null() || count == 0 {
                return;
            }
            let output = unsafe { &mut *(context as *mut Vec<f32>) };
            output.extend_from_slice(unsafe { std::slice::from_raw_parts(samples, count) });
        }
        let mut collected: Vec<f32> = Vec::new();
        let first = ids[0];
        let ready = unsafe {
            hirari_waveform_snapshot_poll(
                first,
                &mut collected as *mut Vec<f32> as *mut c_void,
                Some(collect),
            )
        };
        assert!(ready);
        assert_eq!(collected, vec![1.0, 2.0]);
        // A slot freed by completion accepts new work again.
        let accept_deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if queue_waveform_snapshot(|| vec![3.0]) != 0 {
                break;
            }
            assert!(
                Instant::now() < accept_deadline,
                "completed work must free slots"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    struct LayoutTestContext {
        cancelled: std::sync::atomic::AtomicBool,
    }

    struct LayoutTestResult {
        before: u64,
        after: u64,
        layout: Vec<u8>,
    }

    unsafe extern "C" fn layout_test_compute(
        _context: *mut c_void,
        output: *mut *mut c_void,
    ) -> bool {
        if output.is_null() {
            return false;
        }
        let result = Box::new(LayoutTestResult {
            before: 1,
            after: 1,
            layout: b"{}".to_vec(),
        });
        unsafe { *output = Box::into_raw(result).cast::<c_void>() };
        true
    }

    unsafe extern "C" fn layout_test_read(
        result: *mut c_void,
        before: *mut u64,
        after: *mut u64,
        data: *mut *const u8,
        length: *mut usize,
    ) -> bool {
        if result.is_null() || before.is_null() || after.is_null() || data.is_null() || length.is_null()
        {
            return false;
        }
        let recorded = unsafe { &*result.cast::<LayoutTestResult>() };
        unsafe {
            *before = recorded.before;
            *after = recorded.after;
            *data = recorded.layout.as_ptr();
            *length = recorded.layout.len();
        }
        true
    }

    unsafe extern "C" fn layout_test_destroy_result(result: *mut c_void) {
        if !result.is_null() {
            drop(unsafe { Box::from_raw(result.cast::<LayoutTestResult>()) });
        }
    }

    unsafe extern "C" fn layout_test_destroy_context(context: *mut c_void) {
        if !context.is_null() {
            drop(unsafe { Box::from_raw(context.cast::<LayoutTestContext>()) });
        }
    }

    unsafe extern "C" fn layout_test_set_cancelled(context: *mut c_void) {
        if !context.is_null() {
            unsafe {
                (*context.cast::<LayoutTestContext>())
                    .cancelled
                    .store(true, Ordering::SeqCst);
            }
        }
    }

    unsafe extern "C" fn layout_test_is_cancelled(context: *const c_void) -> bool {
        !context.is_null()
            && unsafe {
                (*context.cast::<LayoutTestContext>())
                    .cancelled
                    .load(Ordering::SeqCst)
            }
    }

    unsafe extern "C" fn layout_test_visit(context: *mut c_void, bytes: *const u8, length: usize) {
        let Some(output) = (unsafe { context.cast::<Vec<u8>>().as_mut() }) else {
            return;
        };
        output.clear();
        if length != 0 {
            output.extend_from_slice(unsafe { std::slice::from_raw_parts(bytes, length) });
        }
    }

    #[test]
    fn layout_snapshots_leave_no_residual_state_after_poll() {
        // The dropped insert-only `finished` set cannot be asserted on
        // directly (it no longer exists, which is the fix); instead pin
        // the observable contract it never influenced: after N sequential
        // request+poll cycles the global layout state holds no active or
        // completed requests, so nothing can accumulate per save.
        let owner = hirari_layout_snapshot_owner_create();
        for _ in 0..25 {
            let context = Box::into_raw(Box::new(LayoutTestContext {
                cancelled: std::sync::atomic::AtomicBool::new(false),
            }))
            .cast::<c_void>();
            let id = unsafe {
                hirari_layout_snapshot_request(
                    owner,
                    context,
                    Some(layout_test_compute),
                    Some(layout_test_read),
                    Some(layout_test_destroy_result),
                    Some(layout_test_destroy_context),
                    Some(layout_test_set_cancelled),
                    Some(layout_test_is_cancelled),
                )
            };
            assert_ne!(id, 0, "layout snapshot request must be accepted");

            let deadline = Instant::now() + Duration::from_secs(10);
            let mut payload = Vec::new();
            loop {
                payload.clear();
                let status = unsafe {
                    hirari_layout_snapshot_poll(
                        id,
                        owner,
                        (&mut payload as *mut Vec<u8>).cast::<c_void>(),
                        Some(layout_test_visit),
                    )
                };
                match status {
                    1 => break,
                    0 => {
                        assert!(Instant::now() < deadline, "layout snapshot must finish");
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    other => panic!("unexpected poll status {other}"),
                }
            }
            assert_eq!(String::from_utf8_lossy(&payload), "READY 1\n{}");
            // Polling consumed the result: a second poll is unknown (2),
            // not pending, and a cancel finds nothing to remove.
            let status = unsafe {
                hirari_layout_snapshot_poll(
                    id,
                    owner,
                    (&mut payload as *mut Vec<u8>).cast::<c_void>(),
                    Some(layout_test_visit),
                )
            };
            assert_eq!(status, 2);
            assert!(!unsafe { hirari_layout_snapshot_cancel(id, owner) });
        }

        let state = layouts().lock().unwrap_or_else(|e| e.into_inner());
        assert!(state.active.is_empty(), "no layout request may stay active");
        assert!(
            state.results.is_empty(),
            "no completed layout result may linger after poll"
        );
    }
}
