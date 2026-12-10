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

/// Abort a transaction without reacquiring the MIDI edit gate.
///
/// # Safety
/// `state` must be a live undo-manager handle and the caller must hold a
/// [`crate::midi_note_edit::MidiEditGateGuard`] until this function returns.
pub(crate) unsafe fn hirari_undo_manager_abort_and_invoke_locked(
    state: *mut std::ffi::c_void,
    _gate: &crate::midi_note_edit::MidiEditGateGuard,
) -> bool {
    let Some(state_mutex) = (unsafe { undo_state(state) }) else { return false; };
    let (callbacks, inverses) = {
        let mut state = state_mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.checked_replay_active {
            return false;
        }
        let Some((_, actions)) = state.transaction.as_ref() else { return false; };
        let mut expected_ids = actions.iter().rev().map(|action| action.undo_callback).collect::<Vec<_>>();
        let Some(callbacks) = callbacks_for(&state, &expected_ids) else { return false; };
        if callbacks.iter().any(|callback| callback.is_checked()) {
            let redo_ids = actions.iter().rev().map(|action| action.redo_callback).collect::<Vec<_>>();
            let Some(inverses) = callbacks_for(&state, &redo_ids) else { return false; };
            state.checked_replay_active = true;
            (callbacks, Some(inverses))
        } else {
            state.abort_transaction(&mut expected_ids);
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
        state.abort_transaction(&mut vec![0; callbacks.len()]);
        state.cleanup_native_callbacks();
    }
    applied
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_begin_transaction(
    state: *mut std::ffi::c_void,
    name: *const u8,
    name_len: usize,
) -> bool {
    let Some(state) = (unsafe { undo_state(state) }) else { return false; };
    let Some(name) = read_name(name, name_len) else { return false; };
    let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.checked_replay_active {
        return false;
    }
    state.begin_transaction(name)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_end_transaction(
    state: *mut std::ffi::c_void,
) -> bool {
    let mut entry_id = 0;
    unsafe { hirari_undo_manager_end_transaction_with_entry_id(state, &mut entry_id) }
}

/// Ends a transaction and reports the exact committed entry identity. Zero
/// means either no transaction was active or it contained no actions.
///
/// # Safety
/// `entry_id` must be null or writable for one `u64`.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_end_transaction_with_entry_id(
    state: *mut std::ffi::c_void,
    entry_id: *mut u64,
) -> bool {
    if let Some(entry_id) = unsafe { entry_id.as_mut() } {
        *entry_id = 0;
    }
    let Some(state) = (unsafe { undo_state(state) }) else { return false; };
    let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.checked_replay_active {
        return false;
    }
    let (ended, recorded_id) = state.end_transaction();
    state.cleanup_native_callbacks();
    if let (Some(entry_id), Some(recorded_id)) = (unsafe { entry_id.as_mut() }, recorded_id) {
        *entry_id = recorded_id;
    }
    ended
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_transaction_active(
    state: *const std::ffi::c_void,
) -> bool {
    let Some(state) = (unsafe { undo_state(state) }) else { return false; };
    state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).transaction.is_some()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_undo_count(
    state: *const std::ffi::c_void,
) -> usize {
    let Some(state) = (unsafe { undo_state(state) }) else { return 0; };
    state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).undo.len()
}

/// Applies a new undo depth to a live manager (round-15 P3-12):
/// replaces the field `trim_undo` consults and trims immediately when
/// shrinking, then releases the native callback contexts of evicted
/// entries (pending callbacks stay retained, as after recording).
/// Returns false only for a null handle; the `.max(1)` floor inside
/// keeps a 0 from disabling history entirely.
///
/// # Safety
/// `state` must be a live undo-manager handle.
pub(crate) unsafe fn hirari_undo_manager_set_max_depth(
    state: *const std::ffi::c_void,
    max_depth: usize,
) -> bool {
    let Some(state) = (unsafe { undo_state(state) }) else { return false; };
    let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    state.set_max_depth(max_depth);
    state.cleanup_native_callbacks();
    true
}

/// The depth a live manager currently trims to, or 0 for a null handle
/// (callers substitute their own default; a live manager is always ≥ 1
/// by construction).
///
/// # Safety
/// `state` must be a live undo-manager handle.
pub(crate) unsafe fn hirari_undo_manager_max_depth(state: *const std::ffi::c_void) -> usize {
    let Some(state) = (unsafe { undo_state(state) }) else { return 0; };
    state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).max_depth
}

/// Stable identity of the next undo/redo entry, or zero for an empty stack.
/// Unlike depth, this does not repeat after redo invalidation or ring eviction.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_top_entry_id(
    state: *const std::ffi::c_void,
    redo: bool,
) -> u64 {
    let Some(state) = (unsafe { undo_state(state) }) else { return 0 };
    let state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let stack = if redo { &state.redo } else { &state.undo };
    stack.back().map(HistoryEntry::id).unwrap_or(0)
}

/// Copies the stable identities of every entry still reachable from either
/// stack. The return value is the required capacity, including when `output`
/// is null; no entries are written when the supplied buffer is too small.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_live_entry_ids_copy(
    state: *const std::ffi::c_void,
    output: *mut u64,
    capacity: usize,
) -> usize {
    let Some(state) = (unsafe { undo_state(state) }) else {
        return 0;
    };
    let state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let ids = state.live_entry_ids();
    if !output.is_null() && capacity >= ids.len() {
        unsafe { std::slice::from_raw_parts_mut(output, ids.len()).copy_from_slice(&ids) };
    }
    ids.len()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_redo_count(
    state: *const std::ffi::c_void,
) -> usize {
    let Some(state) = (unsafe { undo_state(state) }) else { return 0; };
    state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).redo.len()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_apply_history(
    state: *mut std::ffi::c_void,
    redo: bool,
    output: *mut u64,
    capacity: usize,
) -> usize {
    let Some(state) = (unsafe { undo_state(state) }) else { return 0; };
    let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.checked_replay_active {
        return 0;
    }
    let required = state.next_callback_count(redo);
    if required == 0 || output.is_null() || capacity < required {
        return required;
    }
    state.apply_history(redo, unsafe { std::slice::from_raw_parts_mut(output, capacity) })
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_abort_transaction(
    state: *mut std::ffi::c_void,
    output: *mut u64,
    capacity: usize,
) -> usize {
    let Some(state) = (unsafe { undo_state(state) }) else { return 0; };
    let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.checked_replay_active {
        return 0;
    }
    let Some(required) = state.transaction.as_ref().map(|(_, actions)| actions.len()) else { return 0; };
    if required > capacity || (required > 0 && output.is_null()) {
        return required;
    }
    let output = if required == 0 { &mut [] } else {
        unsafe { std::slice::from_raw_parts_mut(output, capacity) }
    };
    state.abort_transaction(output).unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_top_name(
    state: *const std::ffi::c_void,
    redo: bool,
    output: *mut u8,
    capacity: usize,
) -> usize {
    let Some(state) = (unsafe { undo_state(state) }) else { return 0; };
    let state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let stack = if redo { &state.redo } else { &state.undo };
    let Some(entry) = stack.back() else { return 0; };
    let name = entry.name().as_bytes();
    if !output.is_null() {
        let count = capacity.min(name.len());
        unsafe { std::slice::from_raw_parts_mut(output, count).copy_from_slice(&name[..count]) };
    }
    name.len()
}

/// Read-only chronological listing of both history stacks (names and, for
/// standalone actions, monotonic timestamps), for the history panel and
/// labeled Undo/Redo. Pure read: takes the same lock as the counts and
/// mutates nothing.
///
/// # Safety
/// `state` must be a live undo-manager handle.
pub(crate) unsafe fn hirari_undo_manager_history_listing(
    state: *const std::ffi::c_void,
) -> Option<UndoHistoryListing> {
    let Some(state) = (unsafe { undo_state(state) }) else {
        return None;
    };
    let state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    Some(state.history_listing())
}

/// Name of the next undo/redo step (the stack top), or empty for an empty
/// stack. The `String` twin of [`hirari_undo_manager_top_name`] for Rust
/// callers that already hold the manager handle.
///
/// # Safety
/// `state` must be a live undo-manager handle.
pub(crate) unsafe fn hirari_undo_manager_top_entry_name(
    state: *const std::ffi::c_void,
    redo: bool,
) -> String {
    undo_top_name(state, redo)
}

/// Diagnostics line for a completed history operation, clipped to the ring's
/// 95-byte text field exactly as the native facade clipped it.
fn post_undo_log(level: u32, prefix: &str, name: &str) {
    let mut message = String::with_capacity(prefix.len() + name.len());
    message.push_str(prefix);
    message.push_str(name);
    let length = message.len().min(95);
    let log = crate::log_buffer::hirari_log_buffer_default_state();
    unsafe { crate::log_buffer::hirari_log_buffer_post(log, level, 0xA001, message.as_ptr(), length) };
}

fn undo_top_name(state: *const std::ffi::c_void, redo: bool) -> String {
    let Some(state) = (unsafe { undo_state(state) }) else { return String::new(); };
    let state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let stack = if redo { &state.redo } else { &state.undo };
    stack.back().map(|entry| entry.name().to_string()).unwrap_or_default()
}

/// Commit an edit the caller already applied (`perform == false`) or wants
/// replayed now (`perform == true`): invoke the redo side when asked, record
/// the pair, and then log it. Any failure leaves neither side registered nor
/// recorded, matching the native facade.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_commit(
    state: *mut c_void,
    name: *const u8,
    name_len: usize,
    undo_callback: u64,
    redo_callback: u64,
    coalesce: bool,
    perform: bool,
) -> bool {
    if undo_callback == 0 || redo_callback == 0 {
        return false;
    }
    let Some(name) = read_name(name, name_len) else { return false; };
    let recorded = (!perform
        || unsafe { hirari_undo_manager_invoke_native_callback(state, redo_callback) })
        && unsafe {
            hirari_undo_manager_record(
                state,
                name.as_ptr(),
                name.len(),
                undo_callback,
                redo_callback,
                hirari_undo_manager_timestamp_ms(),
                coalesce,
            )
        };
    if !recorded {
        unsafe {
            hirari_undo_manager_discard_native_callback(state, undo_callback);
            hirari_undo_manager_discard_native_callback(state, redo_callback);
        }
        return false;
    }
    post_undo_log(
        0,
        if perform { "UNDO | PERFORMED | " } else { "UNDO | RECORDED | " },
        &name,
    );
    true
}

/// Move one step through history, invoking the recorded callbacks. An empty
/// stack is an observable diagnostic, not a silent no-op.
#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_apply(
    state: *mut c_void,
    redo: bool,
) -> bool {
    let name = undo_top_name(state, redo);
    if !unsafe { hirari_undo_manager_apply_and_invoke(state, redo) } {
        let empty = unsafe { hirari_undo_manager_top_entry_id(state, redo) } == 0;
        let message = match (redo, empty) {
            (true, true) => "REDO_STACK_EMPTY",
            (false, true) => "STACK_EMPTY",
            (true, false) => "REDO_REPLAY_REJECTED",
            (false, false) => "REPLAY_REJECTED",
        };
        post_undo_log(1, "UNDO | ", message);
        return false;
    }
    post_undo_log(0, if redo { "UNDO | REDONE | " } else { "UNDO | UNDONE | " }, &name);
    true
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_live_callback_count(
    state: *const std::ffi::c_void,
) -> usize {
    let Some(state) = (unsafe { undo_state(state) }) else { return 0; };
    state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).live_callback_ids().len()
}

#[no_mangle]
pub unsafe extern "C" fn hirari_undo_manager_clear(state: *mut std::ffi::c_void) {
    let _gate = crate::midi_note_edit::MIDI_EDIT_GATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    unsafe { hirari_undo_manager_clear_locked(state) };
}

/// Clears history without taking the MIDI gate. The caller must hold
/// `MIDI_EDIT_GATE`, which lets project reset clear history and realtime notes
/// as one indivisible control-plane operation.
pub(crate) unsafe fn hirari_undo_manager_clear_locked(state: *mut std::ffi::c_void) {
    let Some(state) = (unsafe { undo_state(state) }) else { return; };
    let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    state.undo.clear();
    state.redo.clear();
    state.transaction = None;
    state.pending_callbacks.clear();
    state.native_callbacks.clear();
}

#[cfg(test)]
mod tests {
    use crate::engine_edit_ext::TrackEditExt;
    use super::{
        hirari_undo_manager_abort_transaction, hirari_undo_manager_apply,
        hirari_undo_manager_apply_history, hirari_undo_manager_begin_transaction,
        hirari_undo_manager_clear, hirari_undo_manager_commit, hirari_undo_manager_create,
        hirari_undo_manager_destroy, hirari_undo_manager_end_transaction,
        hirari_undo_manager_end_transaction_with_entry_id, hirari_undo_manager_history_listing,
        hirari_undo_manager_invoke_native_callback,
        hirari_undo_manager_live_callback_count, hirari_undo_manager_live_entry_ids_copy, hirari_undo_manager_record,
        hirari_undo_manager_record_with_entry_id, hirari_undo_manager_register_native_callback,
        hirari_undo_manager_max_depth, hirari_undo_manager_restore,
        hirari_undo_manager_set_max_depth, hirari_undo_manager_snapshot,
        hirari_undo_manager_top_entry_id, hirari_undo_manager_transaction_active,
        hirari_undo_manager_undo_count,
    };

    unsafe extern "C" fn count_callback(context: *mut std::ffi::c_void) {
        unsafe { *(context as *mut i32) += 1 };
    }

    unsafe extern "C" fn drop_callback(_: *mut std::ffi::c_void) {}

    #[test]
    fn checked_transaction_rolls_back_partial_replay_and_can_be_retried() {
        use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::SeqCst};
        use std::sync::Arc;

        let history = hirari_undo_manager_create(8, 0);
        let value = Arc::new(AtomicI32::new(3));
        let allow_undo = Arc::new(AtomicBool::new(false));
        let allow_redo = Arc::new(AtomicBool::new(true));
        let op = |delta: i32, allowed: Option<Arc<AtomicBool>>| {
            let value = value.clone();
            move || {
                if allowed.as_ref().is_some_and(|allowed| !allowed.load(SeqCst)) {
                    return false;
                }
                value.fetch_add(delta, SeqCst);
                true
            }
        };
        unsafe {
            assert!(hirari_undo_manager_begin_transaction(history, b"Batch".as_ptr(), 5));
            assert!(super::record_checked_action(
                history, "First", op(-1, Some(allow_undo.clone())), op(1, None),
            ));
            assert!(super::record_checked_action(
                history, "Second", op(-2, None), op(2, Some(allow_redo.clone())),
            ));

            assert!(!super::hirari_undo_manager_abort_and_invoke(history));
            assert!(hirari_undo_manager_transaction_active(history));
            assert_eq!(value.load(SeqCst), 3);
            assert!(hirari_undo_manager_end_transaction(history));
            let entry = hirari_undo_manager_top_entry_id(history, false);
            assert_ne!(entry, 0);

            assert!(!hirari_undo_manager_apply(history, false));
            assert_eq!(value.load(SeqCst), 3);
            assert_eq!(hirari_undo_manager_top_entry_id(history, false), entry);
            assert_eq!(hirari_undo_manager_top_entry_id(history, true), 0);
            allow_undo.store(true, SeqCst);
            assert!(hirari_undo_manager_apply(history, false));
            assert_eq!(value.load(SeqCst), 0);

            allow_redo.store(false, SeqCst);
            assert!(!hirari_undo_manager_apply(history, true));
            assert_eq!(value.load(SeqCst), 0);
            assert_eq!(hirari_undo_manager_top_entry_id(history, true), entry);
            assert_eq!(hirari_undo_manager_top_entry_id(history, false), 0);
            allow_redo.store(true, SeqCst);
            assert!(hirari_undo_manager_apply(history, true));
            assert_eq!(value.load(SeqCst), 3);
            assert_eq!(hirari_undo_manager_top_entry_id(history, false), entry);
            hirari_undo_manager_destroy(history);
        }
    }

    #[test]
    fn second_begin_refuses_and_first_transaction_actions_survive_to_abort() {
        // Round-17 P3-5: beginning a transaction while one is active must
        // refuse instead of replacing it (which discarded the first
        // transaction's actions without invoking their undo callbacks).
        unsafe {
            let state = hirari_undo_manager_create(8, 0);
            assert!(hirari_undo_manager_begin_transaction(state, b"first".as_ptr(), 5));
            record(state, "one", 1, 2, 10, false);
            assert!(
                !hirari_undo_manager_begin_transaction(state, b"second".as_ptr(), 6),
                "a second begin must refuse while the first transaction is active"
            );
            assert!(hirari_undo_manager_transaction_active(state));
            // The first transaction's recorded action is intact: aborting
            // reports exactly its undo callback, nothing from "second".
            let mut callbacks = [0u64; 1];
            assert_eq!(hirari_undo_manager_abort_transaction(state, callbacks.as_mut_ptr(), 1), 1);
            assert_eq!(callbacks, [1]);
            assert!(!hirari_undo_manager_transaction_active(state));
            // Normal cycle after the refusal: begin -> record -> commit.
            assert!(hirari_undo_manager_begin_transaction(state, b"second".as_ptr(), 6));
            record(state, "two", 3, 4, 11, false);
            assert!(hirari_undo_manager_end_transaction(state));
            let listing = hirari_undo_manager_history_listing(state).expect("live manager");
            assert_eq!(listing.entries.len(), 1);
            assert_eq!(listing.entries[0].name, "second");
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn failed_abort_then_refused_begin_leaves_first_transaction_committable_and_abortable() {
        use std::sync::atomic::{AtomicBool, AtomicI32, Ordering::SeqCst};
        use std::sync::Arc;

        // Force the abort-failure path of the bug report: a checked undo
        // callback that refuses leaves the transaction intact, and a begin
        // attempted in that state must refuse rather than overwrite it.
        let make_op = |value: Arc<AtomicI32>, delta: i32, allowed: Option<Arc<AtomicBool>>| {
            move || {
                if allowed.as_ref().is_some_and(|allowed| !allowed.load(SeqCst)) {
                    return false;
                }
                value.fetch_add(delta, SeqCst);
                true
            }
        };

        // Committable: after the failed abort and the refused begin, the
        // first transaction still ends as one entry under its own name.
        unsafe {
            let history = hirari_undo_manager_create(8, 0);
            let value = Arc::new(AtomicI32::new(3));
            let allow_undo = Arc::new(AtomicBool::new(false));
            assert!(hirari_undo_manager_begin_transaction(history, b"Batch".as_ptr(), 5));
            assert!(super::record_checked_action(
                history,
                "First",
                make_op(value.clone(), -1, Some(allow_undo.clone())),
                make_op(value.clone(), 1, None),
            ));
            assert!(!super::hirari_undo_manager_abort_and_invoke(history));
            assert!(hirari_undo_manager_transaction_active(history));
            assert_eq!(value.load(SeqCst), 3);
            assert!(
                !hirari_undo_manager_begin_transaction(history, b"Other".as_ptr(), 5),
                "begin must refuse while the un-aborted transaction is active"
            );
            assert!(hirari_undo_manager_transaction_active(history));
            assert!(hirari_undo_manager_end_transaction(history));
            let listing = hirari_undo_manager_history_listing(history).expect("live manager");
            assert_eq!(listing.entries.len(), 1);
            assert_eq!(listing.entries[0].name, "Batch");
            hirari_undo_manager_destroy(history);
        }

        // Abortable: same refusal, then allowing the undo lets the first
        // transaction abort and roll back, after which a new begin works.
        unsafe {
            let history = hirari_undo_manager_create(8, 0);
            let value = Arc::new(AtomicI32::new(3));
            let allow_undo = Arc::new(AtomicBool::new(false));
            assert!(hirari_undo_manager_begin_transaction(history, b"Batch".as_ptr(), 5));
            assert!(super::record_checked_action(
                history,
                "First",
                make_op(value.clone(), -1, Some(allow_undo.clone())),
                make_op(value.clone(), 1, None),
            ));
            assert!(!super::hirari_undo_manager_abort_and_invoke(history));
            assert!(!hirari_undo_manager_begin_transaction(history, b"Other".as_ptr(), 5));
            assert!(hirari_undo_manager_transaction_active(history));
            allow_undo.store(true, SeqCst);
            assert!(super::hirari_undo_manager_abort_and_invoke(history));
            assert_eq!(value.load(SeqCst), 2);
            assert!(!hirari_undo_manager_transaction_active(history));
            assert!(hirari_undo_manager_begin_transaction(history, b"Next".as_ptr(), 4));
            assert!(hirari_undo_manager_end_transaction(history));
            hirari_undo_manager_destroy(history);
        }
    }

    #[test]
    fn commit_and_apply_run_redo_then_undo_and_report_empty_stacks() {
        unsafe {
            let state = hirari_undo_manager_create(8, 0);
            let mut invocations = 0i32;
            let context = &mut invocations as *mut i32 as *mut std::ffi::c_void;
            let undo_id = hirari_undo_manager_register_native_callback(
                state, context, Some(count_callback), Some(drop_callback));
            let redo_id = hirari_undo_manager_register_native_callback(
                state, context, Some(count_callback), Some(drop_callback));
            assert!(undo_id != 0 && redo_id != 0);
            assert!(hirari_undo_manager_commit(
                state, b"gain".as_ptr(), 4, undo_id, redo_id, false, true));
            assert_eq!(invocations, 1);
            assert_eq!(hirari_undo_manager_undo_count(state), 1);
            assert!(hirari_undo_manager_apply(state, false));
            assert_eq!(invocations, 2);
            assert!(hirari_undo_manager_apply(state, true));
            assert_eq!(invocations, 3);
            assert!(!hirari_undo_manager_apply(state, true));
            assert_eq!(invocations, 3);
            hirari_undo_manager_destroy(state);
        }
    }

    unsafe fn record(state: *mut std::ffi::c_void, name: &str, undo: u64, redo: u64, time: u64, coalesce: bool) {
        assert!(unsafe {
            hirari_undo_manager_record(
                state, name.as_ptr(), name.len(), undo, redo, time, coalesce,
            )
        });
    }

    #[test]
    fn coalescing_preserves_first_undo_and_latest_redo_callback() {
        unsafe {
            let state = hirari_undo_manager_create(128, 300);
            record(state, "gain", 1, 2, 1000, true);
            record(state, "gain", 3, 4, 1100, true);
            assert_eq!(hirari_undo_manager_undo_count(state), 1);
            assert_eq!(hirari_undo_manager_live_callback_count(state), 2);
            let mut callbacks = [0u64; 2];
            assert_eq!(hirari_undo_manager_apply_history(state, false, callbacks.as_mut_ptr(), 2), 1);
            assert_eq!(callbacks[0], 1);
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn history_listing_is_chronological_across_both_stacks_and_pure() {
        unsafe {
            let state = hirari_undo_manager_create(128, 300);
            record(state, "one", 1, 2, 1_000, false);
            record(state, "two", 3, 4, 1_100, false);
            // Undo once: "two" moves to the redo stack. The listing must
            // still read chronologically — undo front-to-back, then redo
            // back-to-front — with the cursor (`undo_depth`) on "one".
            let mut callbacks = [0u64; 1];
            assert_eq!(
                hirari_undo_manager_apply_history(state, false, callbacks.as_mut_ptr(), 1),
                1
            );
            let listing = hirari_undo_manager_history_listing(state).expect("live manager");
            assert_eq!(
                listing
                    .entries
                    .iter()
                    .map(|entry| (entry.name.as_str(), entry.timestamp_ms))
                    .collect::<Vec<_>>(),
                vec![("one", Some(1_000)), ("two", Some(1_100))]
            );
            assert_eq!(listing.undo_depth, 1);
            assert_eq!(listing.redo_depth, 1);
            assert!(!listing.transaction_active);
            // Pure read: a second listing is identical and the depths hold.
            assert_eq!(
                hirari_undo_manager_history_listing(state).expect("live manager"),
                listing
            );
            // An open transaction is flagged, never listed as an entry.
            hirari_undo_manager_begin_transaction(state, b"batch".as_ptr(), 5);
            record(state, "inside", 5, 6, 1_200, false);
            let listing = hirari_undo_manager_history_listing(state).expect("live manager");
            assert!(listing.transaction_active);
            assert_eq!(listing.entries.len(), 2);
            assert!(hirari_undo_manager_end_transaction(state));
            let listing = hirari_undo_manager_history_listing(state).expect("live manager");
            assert!(!listing.transaction_active);
            // Committing the transaction is a new branch: it clears the
            // redo stack ("two" is gone) and lands as one named entry.
            assert_eq!(listing.undo_depth, 2);
            assert_eq!(listing.redo_depth, 0);
            assert_eq!(listing.entries.len(), 2);
            assert_eq!(listing.entries[1].name, "batch");
            // A transaction entry carries no timestamp of its own.
            assert_eq!(listing.entries[1].timestamp_ms, None);
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn transaction_undo_runs_reverse_and_redo_runs_forward() {
        unsafe {
            let state = hirari_undo_manager_create(128, 300);
            hirari_undo_manager_begin_transaction(state, b"compound".as_ptr(), 8);
            record(state, "one", 10, 11, 10, true);
            record(state, "two", 20, 21, 11, true);
            assert!(hirari_undo_manager_end_transaction(state));
            let mut callbacks = [0u64; 2];
            assert_eq!(hirari_undo_manager_apply_history(state, false, callbacks.as_mut_ptr(), 2), 2);
            assert_eq!(callbacks, [20, 10]);
            assert_eq!(hirari_undo_manager_apply_history(state, true, callbacks.as_mut_ptr(), 2), 2);
            assert_eq!(callbacks, [11, 21]);
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn exact_entry_ids_survive_coalescing_stack_moves_and_eviction() {
        unsafe {
            let state = hirari_undo_manager_create(2, 300);
            let mut first = 0u64;
            assert!(hirari_undo_manager_record_with_entry_id(
                state, b"gain".as_ptr(), 4, 1, 2, 1_000, true, &mut first
            ));
            assert_ne!(first, 0);
            let mut coalesced = 0u64;
            assert!(hirari_undo_manager_record_with_entry_id(
                state, b"gain".as_ptr(), 4, 3, 4, 1_100, true, &mut coalesced
            ));
            assert_eq!(coalesced, first);

            hirari_undo_manager_begin_transaction(state, b"compound".as_ptr(), 8);
            let mut collected = u64::MAX;
            assert!(hirari_undo_manager_record_with_entry_id(
                state, b"one".as_ptr(), 3, 10, 11, 1_200, false, &mut collected
            ));
            assert_eq!(collected, 0);
            let mut transaction = 0u64;
            assert!(hirari_undo_manager_end_transaction_with_entry_id(state, &mut transaction));
            assert_ne!(transaction, 0);
            assert_ne!(transaction, first);
            assert_eq!(hirari_undo_manager_top_entry_id(state, false), transaction);

            let mut applied = [0u64; 1];
            assert_eq!(
                hirari_undo_manager_apply_history(state, false, applied.as_mut_ptr(), 1),
                1
            );
            assert_eq!(hirari_undo_manager_top_entry_id(state, true), transaction);
            let mut live = [0u64; 4];
            assert_eq!(hirari_undo_manager_live_entry_ids_copy(state, live.as_mut_ptr(), 4), 2);
            assert!(live[..2].contains(&first));
            assert!(live[..2].contains(&transaction));

            // A new branch invalidates the redo entry, then ring eviction drops
            // the old standalone entry. Neither path may recycle either ID.
            let mut branch = 0u64;
            assert!(hirari_undo_manager_record_with_entry_id(
                state, b"pan".as_ptr(), 3, 20, 21, 1_300, false, &mut branch
            ));
            assert!(!live[..2].contains(&branch));
            let mut evicted = 0u64;
            assert!(hirari_undo_manager_record_with_entry_id(
                state, b"pan".as_ptr(), 3, 22, 23, 1_400, false, &mut evicted
            ));
            assert_ne!(evicted, branch);
            assert_ne!(evicted, first);
            assert_ne!(evicted, transaction);
            assert_eq!(hirari_undo_manager_undo_count(state), 2);

            hirari_undo_manager_clear(state);
            let mut after_clear = 0u64;
            assert!(hirari_undo_manager_record_with_entry_id(
                state, b"pan".as_ptr(), 3, 30, 31, 1_500, false, &mut after_clear
            ));
            assert_ne!(after_clear, 0);
            assert_ne!(after_clear, first);
            assert_ne!(after_clear, transaction);
            assert_ne!(after_clear, branch);
            assert_ne!(after_clear, evicted);
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn abort_rolls_back_and_depth_eviction_releases_callbacks() {
        unsafe {
            let state = hirari_undo_manager_create(1, 300);
            hirari_undo_manager_begin_transaction(state, b"abort".as_ptr(), 5);
            record(state, "one", 1, 2, 10, false);
            record(state, "two", 3, 4, 11, false);
            let mut callbacks = [0u64; 2];
            assert_eq!(hirari_undo_manager_abort_transaction(state, callbacks.as_mut_ptr(), 2), 2);
            assert_eq!(callbacks, [3, 1]);
            record(state, "one", 5, 6, 20, false);
            record(state, "two", 7, 8, 30, false);
            assert_eq!(hirari_undo_manager_undo_count(state), 1);
            assert_eq!(hirari_undo_manager_live_callback_count(state), 2);
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn creation_depth_trims_oldest_when_exceeded() {
        // Round-15 P3-12: a manager created at a small depth keeps only
        // the newest N entries; the oldest is evicted first.
        unsafe {
            let state = hirari_undo_manager_create(3, 300);
            record(state, "one", 1, 2, 10, false);
            record(state, "two", 3, 4, 20, false);
            record(state, "three", 5, 6, 30, false);
            record(state, "four", 7, 8, 40, false);
            assert_eq!(hirari_undo_manager_undo_count(state), 3);
            let listing = hirari_undo_manager_history_listing(state).expect("live manager");
            assert_eq!(
                listing.entries.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(),
                vec!["two", "three", "four"],
                "the oldest entry (one) is the one trimmed"
            );
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn live_set_max_depth_shrinks_grows_and_floors() {
        // Round-15 P3-12: the persisted-preference setter applies to a
        // live manager — shrinking trims immediately, growing raises
        // the ceiling for later records, and 0 floors to 1 rather than
        // disabling history.
        unsafe {
            let state = hirari_undo_manager_create(128, 300);
            record(state, "one", 1, 2, 10, false);
            record(state, "two", 3, 4, 20, false);
            record(state, "three", 5, 6, 30, false);
            record(state, "four", 7, 8, 40, false);
            assert_eq!(hirari_undo_manager_max_depth(state), 128);

            assert!(hirari_undo_manager_set_max_depth(state, 2));
            assert_eq!(hirari_undo_manager_max_depth(state), 2);
            assert_eq!(hirari_undo_manager_undo_count(state), 2);
            let listing = hirari_undo_manager_history_listing(state).expect("live manager");
            assert_eq!(
                listing.entries.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(),
                vec!["three", "four"]
            );

            // Growing does not resurrect evicted entries, but later
            // records may now accumulate past the old ceiling.
            assert!(hirari_undo_manager_set_max_depth(state, 4));
            record(state, "five", 9, 10, 50, false);
            record(state, "six", 11, 12, 60, false);
            assert_eq!(hirari_undo_manager_undo_count(state), 4);

            // The manager floor: 0 becomes 1, keeping the newest entry.
            assert!(hirari_undo_manager_set_max_depth(state, 0));
            assert_eq!(hirari_undo_manager_max_depth(state), 1);
            assert_eq!(hirari_undo_manager_undo_count(state), 1);
            let listing = hirari_undo_manager_history_listing(state).expect("live manager");
            assert_eq!(listing.entries[0].name, "six");

            // A null handle reports failure / 0 instead of applying.
            assert!(!hirari_undo_manager_set_max_depth(std::ptr::null(), 8));
            assert_eq!(hirari_undo_manager_max_depth(std::ptr::null()), 0);
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn checkpoint_restores_stacks_callbacks_and_an_open_transaction() {
        unsafe {
            let state = hirari_undo_manager_create(8, 300);
            let mut invocations = 0i32;
            let context = &mut invocations as *mut i32 as *mut std::ffi::c_void;
            let register = || {
                hirari_undo_manager_register_native_callback(
                    state,
                    context,
                    Some(count_callback),
                    Some(drop_callback),
                )
            };
            let old_undo = register();
            let old_redo = register();
            record(state, "committed", old_undo, old_redo, 10, false);
            assert!(hirari_undo_manager_apply(state, false));
            let old_redo_entry = hirari_undo_manager_top_entry_id(state, true);

            // A callback not yet attached to an entry and an unfinished
            // transaction are session state too; neither may disappear when a
            // candidate project clears the live manager.
            let pending_callback = register();
            hirari_undo_manager_begin_transaction(state, b"unfinished".as_ptr(), 10);
            let transaction_undo = register();
            let transaction_redo = register();
            record(state, "inside", transaction_undo, transaction_redo, 11, false);
            let checkpoint = hirari_undo_manager_snapshot(state).unwrap();

            hirari_undo_manager_clear(state);
            let candidate_callback = register();
            record(state, "candidate", candidate_callback, candidate_callback, 12, false);
            assert!(!hirari_undo_manager_transaction_active(state));

            let gate = crate::midi_note_edit::MidiEditGateGuard::lock();
            assert!(hirari_undo_manager_restore(state, &checkpoint, &gate));
            assert_eq!(invocations, 1);
            assert_eq!(hirari_undo_manager_undo_count(state), 0);
            assert_eq!(hirari_undo_manager_top_entry_id(state, true), old_redo_entry);
            assert!(hirari_undo_manager_transaction_active(state));
            assert!(hirari_undo_manager_invoke_native_callback(state, pending_callback));
            assert_eq!(invocations, 2);
            drop(gate);

            // The restored redo entry is still replayable until a new history
            // entry commits; committing the restored transaction then behaves
            // like any fresh edit and invalidates that redo branch.
            assert!(hirari_undo_manager_apply(state, true));
            assert_eq!(invocations, 3);
            assert!(hirari_undo_manager_end_transaction(state));
            assert_eq!(hirari_undo_manager_undo_count(state), 2);
            assert!(!hirari_undo_manager_apply(state, true));
            assert!(hirari_undo_manager_apply(state, false));
            assert_eq!(invocations, 4);
            assert!(hirari_undo_manager_apply(state, false));
            assert_eq!(invocations, 5);
            assert!(!hirari_undo_manager_transaction_active(state));
            hirari_undo_manager_destroy(state);
        }
    }

    #[test]
    fn cxx_engine_transactions_invoke_rust_managed_callback_ids() {
        let engine = crate::new_audio_engine_offline();
        let engine = &*engine;
        let initial_tempo = engine.get_tempo();
        let initial_undo_count = engine.get_undo_count();

        engine.begin_undo_transaction("tempo transaction through Rust history");
        assert!(engine.set_tempo(96.0));
        assert!(engine.set_tempo(84.0));
        assert!(engine.end_undo_transaction());
        assert_eq!(engine.get_undo_count(), initial_undo_count + 1);
        assert_eq!(engine.get_tempo(), 84.0);

        engine.undo();
        assert_eq!(engine.get_tempo(), initial_tempo);
        engine.redo();
        assert_eq!(engine.get_tempo(), 84.0);
    }
}
