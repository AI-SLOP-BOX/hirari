use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Instant;

type NativeCallbackFn = unsafe extern "C" fn(*mut c_void);
enum NativeInvoke {
    Infallible(NativeCallbackFn),
    Checked(unsafe extern "C" fn(*mut c_void) -> bool),
}

struct NativeCallback {
    context: *mut c_void,
    invoke: NativeInvoke,
    destroy: NativeCallbackFn,
}

unsafe impl Send for NativeCallback {}

impl NativeCallback {
    fn run(&self) -> bool {
        unsafe {
            match self.invoke {
                NativeInvoke::Infallible(invoke) => {
                    invoke(self.context);
                    true
                }
                NativeInvoke::Checked(invoke) => invoke(self.context),
            }
        }
    }

    fn is_checked(&self) -> bool {
        matches!(self.invoke, NativeInvoke::Checked(_))
    }
}

impl Drop for NativeCallback {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.context) };
    }
}

#[derive(Clone)]
struct ActionRecord {
    name: String,
    undo_callback: u64,
    redo_callback: u64,
    timestamp_ms: u64,
}

#[derive(Clone)]
enum HistoryEntry {
    Action { id: u64, action: ActionRecord },
    Transaction { id: u64, name: String, actions: Vec<ActionRecord> },
}

impl HistoryEntry {
    fn id(&self) -> u64 {
        match self {
            Self::Action { id, .. } | Self::Transaction { id, .. } => *id,
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::Action { action, .. } => &action.name,
            Self::Transaction { name, .. } => name,
        }
    }

    /// The stored record time of a standalone action, in the undo
    /// manager's monotonic milliseconds (`hirari_undo_manager_timestamp_ms`:
    /// elapsed since the clock's first use, *not* wall-clock epoch).
    /// A transaction stores no timestamp of its own — only its member
    /// actions do — so a transaction entry honestly reports `None`
    /// rather than borrowing a member's time.
    fn timestamp_ms(&self) -> Option<u64> {
        match self {
            Self::Action { action, .. } => Some(action.timestamp_ms),
            Self::Transaction { .. } => None,
        }
    }

    fn callback_ids(&self, redo: bool, output: &mut Vec<u64>) {
        match self {
            Self::Action { action, .. } => {
                output.push(if redo { action.redo_callback } else { action.undo_callback });
            }
            Self::Transaction { actions, .. } => {
                if redo {
                    output.extend(actions.iter().map(|action| action.redo_callback));
                } else {
                    output.extend(actions.iter().rev().map(|action| action.undo_callback));
                }
            }
        }
    }

    fn visit_callback_ids(&self, output: &mut Vec<u64>) {
        match self {
            Self::Action { action, .. } => {
                output.push(action.undo_callback);
                output.push(action.redo_callback);
            }
            Self::Transaction { actions, .. } => {
                for action in actions {
                    output.push(action.undo_callback);
                    output.push(action.redo_callback);
                }
            }
        }
    }
}

struct UndoHistoryState {
    undo: VecDeque<HistoryEntry>,
    redo: VecDeque<HistoryEntry>,
    transaction: Option<(String, Vec<ActionRecord>)>,
    max_depth: usize,
    coalesce_window_ms: u64,
    native_callbacks: HashMap<u64, Arc<NativeCallback>>,
    pending_callbacks: HashSet<u64>,
    next_callback_id: u64,
    next_entry_id: u64,
    checked_replay_active: bool,
}

/// One committed history entry as the read-only listing reports it: the
/// name the transaction system recorded, plus the standalone action's
/// monotonic timestamp when the entry carries one (transactions do not).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UndoHistoryEntryInfo {
    pub(crate) name: String,
    pub(crate) timestamp_ms: Option<u64>,
}

/// A pure-read snapshot of both stacks in chronological order: the undo
/// stack front-to-back, then the redo stack back-to-front (the next redo
/// is the top of its stack, so reversing yields the order those future
/// steps would replay in). `undo_depth` is the cursor: entries below it
/// are applied, the rest are redoable future steps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UndoHistoryListing {
    pub(crate) entries: Vec<UndoHistoryEntryInfo>,
    pub(crate) undo_depth: usize,
    pub(crate) redo_depth: usize,
    pub(crate) transaction_active: bool,
}

/// In-memory checkpoint used by project-load rollback. Callback contexts stay
/// owned by the same engine session; cloning their `Arc`s keeps them alive while
/// candidate hydration clears and rebuilds the live history.
pub(crate) struct UndoHistorySnapshot {
    undo: VecDeque<HistoryEntry>,
    redo: VecDeque<HistoryEntry>,
    transaction: Option<(String, Vec<ActionRecord>)>,
    max_depth: usize,
    coalesce_window_ms: u64,
    native_callbacks: HashMap<u64, Arc<NativeCallback>>,
    pending_callbacks: HashSet<u64>,
    next_callback_id: u64,
    next_entry_id: u64,
}

impl UndoHistoryState {
    fn new(max_depth: usize, coalesce_window_ms: u64) -> Self {
        Self {
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            transaction: None,
            max_depth: max_depth.max(1),
            coalesce_window_ms,
            native_callbacks: HashMap::new(),
            pending_callbacks: HashSet::new(),
            next_callback_id: 1,
            next_entry_id: 1,
            checked_replay_active: false,
        }
    }

    fn snapshot(&self) -> UndoHistorySnapshot {
        UndoHistorySnapshot {
            undo: self.undo.clone(),
            redo: self.redo.clone(),
            transaction: self.transaction.clone(),
            max_depth: self.max_depth,
            coalesce_window_ms: self.coalesce_window_ms,
            native_callbacks: self.native_callbacks.clone(),
            pending_callbacks: self.pending_callbacks.clone(),
            next_callback_id: self.next_callback_id,
            next_entry_id: self.next_entry_id,
        }
    }

    fn restore(&mut self, snapshot: &UndoHistorySnapshot) {
        self.undo = snapshot.undo.clone();
        self.redo = snapshot.redo.clone();
        self.transaction = snapshot.transaction.clone();
        self.max_depth = snapshot.max_depth;
        self.coalesce_window_ms = snapshot.coalesce_window_ms;
        self.native_callbacks = snapshot.native_callbacks.clone();
        self.pending_callbacks = snapshot.pending_callbacks.clone();
        self.next_callback_id = snapshot.next_callback_id;
        self.next_entry_id = snapshot.next_entry_id;
    }

    fn allocate_entry_id(&mut self) -> u64 {
        loop {
            let id = self.next_entry_id;
            self.next_entry_id = self.next_entry_id.wrapping_add(1);
            if id != 0 {
                return id;
            }
        }
    }

    fn register_callback(
        &mut self,
        context: *mut c_void,
        invoke: NativeInvoke,
        destroy: NativeCallbackFn,
    ) -> u64 {
        loop {
            let id = self.next_callback_id;
            self.next_callback_id = self.next_callback_id.wrapping_add(1);
            if id != 0 && !self.native_callbacks.contains_key(&id) {
                self.native_callbacks.insert(
                    id,
                    Arc::new(NativeCallback { context, invoke, destroy }),
                );
                self.pending_callbacks.insert(id);
                return id;
            }
        }
    }

    /// Returns the exact standalone entry identity. Actions collected by an
    /// open transaction have no identity until `end_transaction` commits it.
    fn record(&mut self, action: ActionRecord, coalesce: bool) -> Option<u64> {
        if let Some((_, actions)) = &mut self.transaction {
            actions.push(action);
            return None;
        }

        if coalesce {
            if let Some(HistoryEntry::Action { id, action: previous, .. }) = self.undo.back_mut() {
                if previous.name == action.name
                    && action.timestamp_ms >= previous.timestamp_ms
                    && action.timestamp_ms - previous.timestamp_ms <= self.coalesce_window_ms
                {
                    previous.redo_callback = action.redo_callback;
                    previous.timestamp_ms = action.timestamp_ms;
                    self.redo.clear();
                    return Some(*id);
                }
            }
        }

        let id = self.allocate_entry_id();
        self.undo.push_back(HistoryEntry::Action { id, action });
        self.trim_undo();
        self.redo.clear();
        Some(id)
    }

    fn trim_undo(&mut self) {
        while self.undo.len() > self.max_depth {
            self.undo.pop_front();
        }
    }

    /// Applies a new depth live (round-15 P3-12): the field `trim_undo`
    /// consults on every record, so replacing it takes effect on the
    /// next recorded entry without rebuilding the manager. Shrinking
    /// trims immediately; growing only raises the ceiling. The floor
    /// stays the manager's own `.max(1)` — the persisted-preference
    /// range (8..=1024) is enforced by the callers that clamp user
    /// input, not here, so internal/tests depths below 8 keep working.
    /// Note the redo stack is intentionally not trimmed, matching the
    /// record-time policy (only fresh undo entries evict).
    fn set_max_depth(&mut self, max_depth: usize) {
        self.max_depth = max_depth.max(1);
        self.trim_undo();
    }

    /// Opens a transaction, or refuses (`false`, the existing idiom of
    /// [`Self::end_transaction`]'s inactive case and the FFI wrapper's
    /// checked-replay case) when one is already active. Replacing the
    /// active transaction would discard its recorded actions without
    /// invoking their undo callbacks, making those edits permanent and
    /// non-undoable; the caller must end or abort it first. The host
    /// layer (`undo_edit_host`) already aborts an unfinished transaction
    /// before beginning its replacement, so that path is unaffected.
    fn begin_transaction(&mut self, name: String) -> bool {
        if self.transaction.is_some() {
            return false;
        }
        self.transaction = Some((
            if name.is_empty() { "transaction".to_owned() } else { name },
            Vec::new(),
        ));
        true
    }

    /// Returns `(ended, entry_id)`. An empty transaction ended successfully but
    /// deliberately has no history identity; an inactive transaction is false.
    fn end_transaction(&mut self) -> (bool, Option<u64>) {
        let Some((name, actions)) = self.transaction.take() else {
            return (false, None);
        };
        if actions.is_empty() {
            return (true, None);
        }
        let id = self.allocate_entry_id();
        self.undo.push_back(HistoryEntry::Transaction { id, name, actions });
        self.trim_undo();
        self.redo.clear();
        (true, Some(id))
    }

    fn next_callback_count(&self, redo: bool) -> usize {
        let stack = if redo { &self.redo } else { &self.undo };
        let Some(entry) = stack.back() else { return 0; };
        match entry {
            HistoryEntry::Action { .. } => 1,
            HistoryEntry::Transaction { actions, .. } => actions.len(),
        }
    }

    fn apply_history(&mut self, redo: bool, output: &mut [u64]) -> usize {
        let required = self.next_callback_count(redo);
        if required == 0 || output.len() < required {
            return required;
        }
        let (source, destination) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some(entry) = source.pop_back() else { return 0; };
        let mut callback_ids = Vec::with_capacity(required);
        entry.callback_ids(redo, &mut callback_ids);
        output[..required].copy_from_slice(&callback_ids);
        destination.push_back(entry);
        required
    }

    fn abort_transaction(&mut self, output: &mut [u64]) -> Option<usize> {
        let required = self.transaction.as_ref()?.1.len();
        if output.len() < required {
            return Some(required);
        }
        let (_, actions) = self.transaction.take()?;
        for (output_id, action) in output.iter_mut().zip(actions.iter().rev()) {
            *output_id = action.undo_callback;
        }
        Some(required)
    }

    fn live_callback_ids(&self) -> Vec<u64> {
        let mut output = Vec::new();
        for entry in self.undo.iter().chain(self.redo.iter()) {
            entry.visit_callback_ids(&mut output);
        }
        if let Some((_, actions)) = &self.transaction {
            for action in actions {
                output.push(action.undo_callback);
                output.push(action.redo_callback);
            }
        }
        output.sort_unstable();
        output.dedup();
        output
    }

    fn live_entry_ids(&self) -> Vec<u64> {
        let mut ids = self
            .undo
            .iter()
            .chain(self.redo.iter())
            .map(HistoryEntry::id)
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids
    }

    fn cleanup_native_callbacks(&mut self) {
        let mut retained = self.live_callback_ids().into_iter().collect::<HashSet<_>>();
        retained.extend(self.pending_callbacks.iter().copied());
        self.native_callbacks.retain(|id, _| retained.contains(id));
    }

    /// Pure read of both stacks; never mutates, records, or replays.
    /// An open (uncommitted) transaction is reported via the flag only —
    /// it is not yet a history entry and is never listed.
    fn history_listing(&self) -> UndoHistoryListing {
        UndoHistoryListing {
            entries: self
                .undo
                .iter()
                .chain(self.redo.iter().rev())
                .map(|entry| UndoHistoryEntryInfo {
                    name: entry.name().to_owned(),
                    timestamp_ms: entry.timestamp_ms(),
                })
                .collect(),
            undo_depth: self.undo.len(),
            redo_depth: self.redo.len(),
            transaction_active: self.transaction.is_some(),
        }
    }
}

fn invoke_native_callbacks(state: &Mutex<UndoHistoryState>, ids: &[u64]) -> bool {
    let callbacks = {
        let state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        ids.iter()
            .map(|id| state.native_callbacks.get(id).cloned())
            .collect::<Option<Vec<_>>>()
    };
    let Some(callbacks) = callbacks else { return false; };
    callbacks.iter().all(|callback| callback.run())
}

fn callbacks_for(state: &UndoHistoryState, ids: &[u64]) -> Option<Vec<Arc<NativeCallback>>> {
    ids.iter()
        .map(|id| state.native_callbacks.get(id).cloned())
        .collect()
}

fn invoke_callbacks(callbacks: Vec<Arc<NativeCallback>>) {
    for callback in callbacks {
        callback.run();
    }
}

/// A checked callback returns false before changing the project. If an
/// earlier member already ran, replay its inverse in reverse order so a
/// compound edit stays on the original side of the history cursor.
fn invoke_checked_callbacks(
    callbacks: &[Arc<NativeCallback>],
    inverses: &[Arc<NativeCallback>],
) -> bool {
    for (index, callback) in callbacks.iter().enumerate() {
        if !callback.run() {
            for inverse in inverses[..index].iter().rev() {
                if !inverse.run() {
                    post_undo_log(1, "UNDO | ", "TRANSACTION_ROLLBACK_REJECTED");
                }
            }
            return false;
        }
    }
    true
}

static CLOCK_ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

#[no_mangle]
pub extern "C" fn hirari_undo_manager_timestamp_ms() -> u64 {
    let origin = CLOCK_ORIGIN.get_or_init(Instant::now);
    Instant::now()
        .saturating_duration_since(*origin)
        .as_millis()
        .min(u64::MAX as u128) as u64
}

#[no_mangle]
pub extern "C" fn hirari_undo_manager_create(
    max_depth: usize,
    coalesce_window_ms: u64,
) -> *mut std::ffi::c_void {
    Box::into_raw(Box::new(Mutex::new(UndoHistoryState::new(
        max_depth,
        coalesce_window_ms,
    ))))
    .cast()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_destroy(state: *mut std::ffi::c_void) {
    if !state.is_null() {
        unsafe { drop(Box::from_raw(state.cast::<Mutex<UndoHistoryState>>())) };
    }
}

unsafe fn undo_state<'a>(state: *const std::ffi::c_void) -> Option<&'a Mutex<UndoHistoryState>> {
    if state.is_null() {
        None
    } else {
        Some(unsafe { &*state.cast::<Mutex<UndoHistoryState>>() })
    }
}

/// Captures both history stacks, an open transaction, callback ownership, and
/// the monotonic identity allocators without dropping any native context.
///
/// # Safety
/// `state` must be a live undo-manager handle. Project rollback calls this while
/// holding the MIDI edit gate so native history mutation cannot interleave.
pub(crate) unsafe fn hirari_undo_manager_snapshot(
    state: *const std::ffi::c_void,
) -> Option<UndoHistorySnapshot> {
    let state = unsafe { undo_state(state) }?;
    let state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    Some(state.snapshot())
}

/// Replaces live history with a checkpoint captured from the same session.
/// Cloning the checkpoint's callback `Arc`s revives contexts that candidate
/// hydration may already have released from the live registry.
///
/// # Safety
/// `state` must be a live undo-manager handle and the caller must hold a
/// [`crate::midi_note_edit::MidiEditGateGuard`] until this function returns.
pub(crate) unsafe fn hirari_undo_manager_restore(
    state: *mut std::ffi::c_void,
    snapshot: &UndoHistorySnapshot,
    _gate: &crate::midi_note_edit::MidiEditGateGuard,
) -> bool {
    let Some(state) = (unsafe { undo_state(state) }) else {
        return false;
    };
    let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    state.restore(snapshot);
    true
}

fn read_name(name: *const u8, name_len: usize) -> Option<String> {
    if name_len == 0 {
        return Some(String::new());
    }
    if name.is_null() {
        return None;
    }
    Some(String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(name, name_len) }).into_owned())
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_record(
    state: *mut std::ffi::c_void,
    name: *const u8,
    name_len: usize,
    undo_callback: u64,
    redo_callback: u64,
    timestamp_ms: u64,
    coalesce: bool,
) -> bool {
    unsafe {
        hirari_undo_manager_record_with_entry_id(
            state,
            name,
            name_len,
            undo_callback,
            redo_callback,
            timestamp_ms,
            coalesce,
            std::ptr::null_mut(),
        )
    }
}

/// Record variant that reports the exact standalone entry created or coalesced
/// by this call. Zero means the action was collected by an open transaction.
///
/// # Safety
/// `entry_id` must be null or writable for one `u64`.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_record_with_entry_id(
    state: *mut std::ffi::c_void,
    name: *const u8,
    name_len: usize,
    undo_callback: u64,
    redo_callback: u64,
    timestamp_ms: u64,
    coalesce: bool,
    entry_id: *mut u64,
) -> bool {
    if let Some(entry_id) = unsafe { entry_id.as_mut() } {
        *entry_id = 0;
    }
    let Some(state) = (unsafe { undo_state(state) }) else { return false; };
    let Some(name) = read_name(name, name_len) else { return false; };
    if undo_callback == 0 || redo_callback == 0 {
        return false;
    }
    let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.checked_replay_active {
        return false;
    }
    let recorded_id = state.record(
        ActionRecord { name, undo_callback, redo_callback, timestamp_ms },
        coalesce,
    );
    state.pending_callbacks.remove(&undo_callback);
    state.pending_callbacks.remove(&redo_callback);
    state.cleanup_native_callbacks();
    if let (Some(entry_id), Some(recorded_id)) = (unsafe { entry_id.as_mut() }, recorded_id) {
        *entry_id = recorded_id;
    }
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_register_native_callback(
    state: *mut std::ffi::c_void,
    context: *mut c_void,
    invoke: Option<NativeCallbackFn>,
    destroy: Option<NativeCallbackFn>,
) -> u64 {
    let Some(state) = (unsafe { undo_state(state) }) else { return 0; };
    let (Some(invoke), Some(destroy)) = (invoke, destroy) else { return 0; };
    state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
        .register_callback(context, NativeInvoke::Infallible(invoke), destroy)
}

/// Records an already applied edit whose replay may fail without changing
/// the project. The normal undo/redo path keeps a refused entry retryable.
pub(crate) fn record_checked_action(
    state: *mut c_void,
    name: &str,
    undo: impl Fn() -> bool + 'static,
    redo: impl Fn() -> bool + 'static,
) -> bool {
    type Callback = Box<dyn Fn() -> bool>;
    unsafe extern "C" fn run(context: *mut c_void) -> bool {
        let callback = unsafe { &*context.cast::<Callback>() };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(callback)).unwrap_or(false)
    }
    unsafe extern "C" fn destroy(context: *mut c_void) {
        unsafe { drop(Box::from_raw(context.cast::<Callback>())) };
    }
    let Some(history) = (unsafe { undo_state(state) }) else { return false; };
    let (undo_id, redo_id) = {
        let mut history = history.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if history.checked_replay_active {
            return false;
        }
        let mut register = |callback: Callback| {
            let context = Box::into_raw(Box::new(callback)).cast();
            history.register_callback(context, NativeInvoke::Checked(run), destroy)
        };
        (register(Box::new(undo)), register(Box::new(redo)))
    };
    unsafe { hirari_undo_manager_commit(state, name.as_ptr(), name.len(), undo_id, redo_id, false, false) }
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_invoke_native_callback(
    state: *mut std::ffi::c_void,
    callback_id: u64,
) -> bool {
    let Some(state) = (unsafe { undo_state(state) }) else { return false; };
    invoke_native_callbacks(state, &[callback_id])
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_discard_native_callback(
    state: *mut std::ffi::c_void,
    callback_id: u64,
) {
    let Some(state) = (unsafe { undo_state(state) }) else { return; };
    let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    state.pending_callbacks.remove(&callback_id);
    state.cleanup_native_callbacks();
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_apply_and_invoke(
    state: *mut std::ffi::c_void,
    redo: bool,
) -> bool {
    let gate = crate::midi_note_edit::MidiEditGateGuard::lock();
    unsafe { hirari_undo_manager_apply_and_invoke_locked(state, redo, &gate) }
}

/// Replay one history entry without reacquiring the MIDI edit gate.
///
/// # Safety
/// `state` must be a live undo-manager handle and the caller must hold a
/// [`crate::midi_note_edit::MidiEditGateGuard`] until this function returns.
pub(crate) unsafe fn hirari_undo_manager_apply_and_invoke_locked(
    state: *mut std::ffi::c_void,
    redo: bool,
    _gate: &crate::midi_note_edit::MidiEditGateGuard,
) -> bool {
    let Some(state_mutex) = (unsafe { undo_state(state) }) else { return false; };
    let (callbacks, inverses) = {
        let mut state = state_mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.checked_replay_active {
            return false;
        }
        let required = state.next_callback_count(redo);
        if required == 0 { return false; }
        let stack = if redo { &state.redo } else { &state.undo };
        let Some(entry) = stack.back() else { return false; };
        let mut expected_ids = Vec::with_capacity(required);
        entry.callback_ids(redo, &mut expected_ids);
        let Some(callbacks) = callbacks_for(&state, &expected_ids) else { return false; };
        if callbacks.iter().any(|callback| callback.is_checked()) {
            let mut undo_ids = Vec::with_capacity(required);
            entry.callback_ids(!redo, &mut undo_ids);
            undo_ids.reverse();
            let Some(inverses) = callbacks_for(&state, &undo_ids) else { return false; };
            state.checked_replay_active = true;
            (callbacks, Some(inverses))
        } else {
            if state.apply_history(redo, &mut expected_ids) != required {
                return false;
            }
            state.cleanup_native_callbacks();
            (callbacks, None)
        }
    };
    let Some(inverses) = inverses else {
        invoke_callbacks(callbacks);
        return true;
    };
    let applied = invoke_checked_callbacks(&callbacks, &inverses);
    let mut state = state_mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    state.checked_replay_active = false;
    if applied {
        state.apply_history(redo, &mut vec![0; callbacks.len()]);
        state.cleanup_native_callbacks();
    }
    applied
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_abort_and_invoke(
    state: *mut std::ffi::c_void,
) -> bool {
    let gate = crate::midi_note_edit::MidiEditGateGuard::lock();
    unsafe { hirari_undo_manager_abort_and_invoke_locked(state, &gate) }
}
