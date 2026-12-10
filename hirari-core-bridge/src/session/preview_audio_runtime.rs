use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::collections::VecDeque;
use std::fs;
use std::fs::File;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

struct PreviewDecodeResult {
    generation: u64,
    samples: Result<(Vec<f32>, f64), String>,
}

// Completion queues are per-runtime, not process-global: a scan or decode
// queued by one core must only be consumable by that same core. Sharing a
// static queue let any other polling core steal (and discard) the result.

/// Slow indexing phase of a library scan: walks the directory, probes each
/// candidate and hashes its bytes. Pure filesystem work with no runtime
/// access, so callers may run it on a worker thread and apply the result
/// later through [`PreviewAudioRuntime::apply_index`].
pub fn index_audio_library(root: &Path) -> Result<Vec<PreviewAudioIndexEntry>, String> {
    if !root.is_dir() {
        // Keep filesystem details out of user-facing diagnostics. The
        // caller can still inspect the original path internally when
        // needed, but the UI must not expose the OS home directory.
        return Err("audio library is not a directory".to_owned());
    }
    let mut paths = Vec::new();
    collect_audio_files(root, &mut paths)?;
    paths.sort();
    let mut entries = Vec::new();
    for path in paths {
        // A recursive library scan is best-effort: one partial download or
        // mislabeled file must not poison the whole browser catalog. Direct
        // registration remains strict and reports the decode error.
        let Ok(metadata) = probe_audio(&path) else {
            continue;
        };
        let bytes = fs::read(&path).map_err(|error| error.to_string())?;
        entries.push(PreviewAudioIndexEntry {
            path,
            sample_rate: metadata.0,
            channels: metadata.1,
            frame_count: metadata.2,
            content_hash: sha256_hex(&bytes),
        });
    }
    Ok(entries)
}

/// One indexed library file: everything a scan needs except the ID, which is
/// regenerated on apply. Pure data so the slow indexing phase can run on a
/// worker thread without sharing the runtime.
#[derive(Clone, Debug)]
pub struct PreviewAudioIndexEntry {
    pub path: PathBuf,
    pub sample_rate: f64,
    pub channels: u16,
    pub frame_count: u64,
    pub content_hash: String,
}

struct PreviewScanResult {
    generation: u64,
    entries: Result<Vec<PreviewAudioIndexEntry>, String>,
}

/// Bounds preview decode/scan concurrency. Mirrors `MAX_ACTIVE_IMPORTS`
/// (2, region_jobs.rs) rather than the waveform pending cap (8,
/// async_snapshots.rs): a decode retains full PCM, so at most two decodes
/// (and two scans) may run at once per runtime. Work queued beyond the cap
/// coalesces into a single latest-only pending slot, so rapid preview
/// clicks cannot spawn unbounded detached threads holding full PCM buffers
/// for every superseded selection.
const MAX_PREVIEW_WORK_IN_FLIGHT: usize = 2;

type PreviewDecodeFn = fn(&Path) -> Result<(Vec<f32>, f64), String>;
type PreviewScanFn = fn(&Path) -> Result<Vec<PreviewAudioIndexEntry>, String>;

/// In-flight/pending accounting for one work kind. Invariant: a pending
/// item exists only while `in_flight` is at the cap, and it is the newest
/// queued generation — older pending work is overwritten (superseded)
/// rather than executed.
struct WorkGate<T> {
    in_flight: usize,
    pending: Option<(u64, T)>,
}

impl<T> WorkGate<T> {
    fn new() -> Self {
        Self {
            in_flight: 0,
            pending: None,
        }
    }

    /// Claims a slot and returns the work to run, or parks it as the
    /// (only) pending item, replacing any previously parked work.
    fn claim(&mut self, generation: u64, work: T) -> Option<T> {
        if self.in_flight >= MAX_PREVIEW_WORK_IN_FLIGHT {
            self.pending = Some((generation, work));
            None
        } else {
            self.in_flight += 1;
            Some(work)
        }
    }

    /// Releases one slot and returns the pending item to run next, if it is
    /// still the current generation. The generation is loaded while the
    /// caller holds the gate lock, so a superseded pending item is dropped
    /// here and the slot simply frees up for the next claim.
    fn release(&mut self, current_generation: &AtomicU64) -> Option<(u64, T)> {
        self.in_flight = self.in_flight.saturating_sub(1);
        let (generation, work) = self.pending.take()?;
        if generation != current_generation.load(Ordering::Acquire) {
            return None;
        }
        self.in_flight += 1;
        Some((generation, work))
    }
}

fn push_bounded<T>(queue: &mut VecDeque<T>) {
    while queue.len() > 4 {
        queue.pop_front();
    }
}

#[derive(Clone, Debug)]
pub struct PreviewAudioAsset {
    pub id: u64,
    pub path: PathBuf,
    pub samples: Vec<f32>,
    pub sample_rate: f64,
    pub channels: u16,
    pub frame_count: u64,
    pub content_hash: String,
}

pub struct PreviewAudioRuntime {
    assets: HashMap<u64, PreviewAudioAsset>,
    pads: [Option<u64>; 16],
    preview_results: Arc<Mutex<VecDeque<PreviewDecodeResult>>>,
    preview_generation: Arc<AtomicU64>,
    preview_gate: Arc<Mutex<WorkGate<PathBuf>>>,
    scan_results: Arc<Mutex<VecDeque<PreviewScanResult>>>,
    scan_generation: Arc<AtomicU64>,
    scan_gate: Arc<Mutex<WorkGate<PathBuf>>>,
}

impl Default for PreviewAudioRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl PreviewAudioRuntime {
    pub fn new() -> Self {
        Self {
            assets: HashMap::new(),
            pads: [None; 16],
            preview_results: Arc::new(Mutex::new(VecDeque::new())),
            preview_generation: Arc::new(AtomicU64::new(0)),
            preview_gate: Arc::new(Mutex::new(WorkGate::new())),
            scan_results: Arc::new(Mutex::new(VecDeque::new())),
            scan_generation: Arc::new(AtomicU64::new(0)),
            scan_gate: Arc::new(Mutex::new(WorkGate::new())),
        }
    }

    /// Starts file probing/decoding on a worker thread. The engine itself is
    /// never moved across threads; only immutable decoded PCM crosses back
    /// through the bounded completion queue. At most
    /// [`MAX_PREVIEW_WORK_IN_FLIGHT`] decodes run at once; further requests
    /// coalesce into one pending slot holding only the newest generation,
    /// and a worker whose generation was superseded skips (or discards)
    /// its decode instead of retaining PCM nobody will consume.
    pub fn queue_decode(&self, path: PathBuf) -> u64 {
        self.queue_decode_with(path, decode_audio)
    }

    fn queue_decode_with(&self, path: PathBuf, decode_fn: PreviewDecodeFn) -> u64 {
        let generation = self.preview_generation.fetch_add(1, Ordering::AcqRel) + 1;
        let claimed = {
            let mut gate = self
                .preview_gate
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            gate.claim(generation, path)
        };
        let Some(path) = claimed else {
            // Parked as the newest pending decode; a finishing worker
            // drains it. This generation may be superseded (and dropped
            // from the pending slot) before it ever runs.
            return generation;
        };
        if !spawn_decode_worker(
            &self.preview_gate,
            &self.preview_results,
            &self.preview_generation,
            decode_fn,
            generation,
            path,
        ) {
            push_decode_error_if_current(
                &self.preview_results,
                &self.preview_generation,
                generation,
                "failed to start preview decode",
            );
            drain_decode_gate(
                self.preview_gate.clone(),
                self.preview_results.clone(),
                self.preview_generation.clone(),
                decode_fn,
            );
        }
        generation
    }

    /// Returns the newest completed decode and discards stale selections.
    pub fn take_completed_decode(&self) -> Option<(u64, Result<(Vec<f32>, f64), String>)> {
        let mut queue = self
            .preview_results
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let newest = queue.pop_back()?;
        queue.clear();
        Some((newest.generation, newest.samples))
    }

    pub fn scan(&mut self, root: &Path) -> Result<usize, String> {
        if !root.is_dir() {
            // Keep filesystem details out of user-facing diagnostics. The
            // caller can still inspect the original path internally when
            // needed, but the UI must not expose the OS home directory.
            return Err("audio library is not a directory".to_owned());
        }
        let entries = index_audio_library(root)?;
        Ok(self.apply_index(&entries))
    }

    /// Applies a completed index produced by [`index_audio_library`]. This is
    /// the fast phase of a scan: no filesystem reads, no hashing, so the lock
    /// is held for microseconds and the caller may run the slow phase on a
    /// worker thread.
    pub fn apply_index(&mut self, entries: &[PreviewAudioIndexEntry]) -> usize {
        self.assets.clear();
        // A scan replaces the asset namespace. Old pad assignments must not
        // survive and accidentally point at a different file after IDs are
        // regenerated.
        self.pads = [None; 16];
        let mut used_ids = std::collections::HashSet::with_capacity(entries.len());
        for entry in entries {
            let id = stable_asset_id(entry.content_hash.as_bytes(), &mut used_ids);
            self.assets.insert(
                id,
                PreviewAudioAsset {
                    id,
                    path: entry.path.clone(),
                    samples: Vec::new(),
                    sample_rate: entry.sample_rate,
                    channels: entry.channels,
                    frame_count: entry.frame_count,
                    content_hash: entry.content_hash.clone(),
                },
            );
        }
        self.assets.len()
    }

    /// Starts the slow indexing phase (directory walk, probe, read, hash) on
    /// a worker thread and returns its generation. The engine/runtime is
    /// never moved across threads; only pure index entries cross back through
    /// the bounded completion queue, mirroring [`PreviewAudioRuntime::queue_decode`].
    pub fn queue_scan(&self, root: PathBuf) -> u64 {
        self.queue_scan_with(root, index_audio_library)
    }

    fn queue_scan_with(&self, root: PathBuf, scan_fn: PreviewScanFn) -> u64 {
        let generation = self.scan_generation.fetch_add(1, Ordering::AcqRel) + 1;
        let claimed = {
            let mut gate = self
                .scan_gate
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            gate.claim(generation, root)
        };
        let Some(root) = claimed else {
            return generation;
        };
        if !spawn_scan_worker(
            &self.scan_gate,
            &self.scan_results,
            &self.scan_generation,
            scan_fn,
            generation,
            root,
        ) {
            push_scan_error_if_current(
                &self.scan_results,
                &self.scan_generation,
                generation,
                "failed to start preview scan",
            );
            drain_scan_gate(
                self.scan_gate.clone(),
                self.scan_results.clone(),
                self.scan_generation.clone(),
                scan_fn,
            );
        }
        generation
    }

    /// Returns the newest completed scan index and discards stale results.
    pub fn take_completed_scan(
        &self,
    ) -> Option<(u64, Result<Vec<PreviewAudioIndexEntry>, String>)> {
        let mut queue = self
            .scan_results
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let newest = queue.pop_back()?;
        queue.clear();
        Some((newest.generation, newest.entries))
    }

    pub fn preload(&mut self, id: u64) -> Result<(), String> {
        let asset = self
            .assets
            .get_mut(&id)
            .ok_or_else(|| "audio asset not found".to_string())?;
        let (samples, sample_rate) = decode_audio(&asset.path)?;
        asset.samples = samples;
        asset.sample_rate = sample_rate;
        asset.channels = asset.channels.max(1);
        asset.frame_count = asset.samples.len() as u64;
        if asset.content_hash.is_empty() {
            asset.content_hash = sha256_hex(&fs::read(&asset.path).map_err(|e| e.to_string())?);
        }
        Ok(())
    }

    pub fn register_file(&mut self, path: &Path) -> Result<u64, String> {
        if !path.is_file() {
            return Err("audio file not found".into());
        }
        if let Some(existing) = self
            .assets
            .values()
            .find(|asset| asset.path == path)
            .map(|asset| asset.id)
        {
            return Ok(existing);
        }
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        let content_hash = sha256_hex(&bytes);
        let mut used_ids = self.assets.keys().copied().collect();
        let (metadata_sample_rate, metadata_channels, metadata_frames) = probe_audio(path)?;
        let id = stable_asset_id(content_hash.as_bytes(), &mut used_ids);
        let mut asset = PreviewAudioAsset {
            id,
            path: path.to_path_buf(),
            samples: Vec::new(),
            sample_rate: metadata_sample_rate,
            channels: metadata_channels,
            frame_count: metadata_frames,
            content_hash,
        };
        let (samples, sample_rate) = decode_audio(path)?;
        asset.samples = samples;
        asset.sample_rate = sample_rate;
        asset.frame_count = asset.samples.len() as u64;
        self.assets.insert(id, asset);
        Ok(id)
    }

    pub fn assign_pad(&mut self, pad: usize, id: Option<u64>) -> bool {
        if pad >= self.pads.len() || id.is_some_and(|value| !self.assets.contains_key(&value)) {
            return false;
        }
        self.pads[pad] = id;
        true
    }

    pub fn pad_asset(&self, pad: usize) -> Option<u64> {
        self.pads.get(pad).copied().flatten()
    }

    pub fn pad_samples(&self, pad: usize) -> Option<Vec<f32>> {
        let id = self.pad_asset(pad)?;
        self.asset_samples(id)
    }

    pub fn asset_samples(&self, id: u64) -> Option<Vec<f32>> {
        self.asset_audio(id).map(|(samples, _)| samples)
    }

    pub fn pad_audio(&self, pad: usize) -> Option<(Vec<f32>, f64)> {
        let id = self.pad_asset(pad)?;
        self.asset_audio(id)
    }

    pub fn asset_audio(&self, id: u64) -> Option<(Vec<f32>, f64)> {
        let asset = self.assets.get(&id)?;
        if asset.samples.is_empty() {
            return None;
        }
        Some((asset.samples.clone(), asset.sample_rate))
    }

    /// Returns a preview rendered at the project tempo. The common source and
    /// project BPM values define one shared resampling ratio, so loop previews
    /// follow tempo without mutating the catalog's original audio.
    pub fn tempo_synced_audio(
        &self,
        id: u64,
        source_bpm: f64,
        project_bpm: f64,
    ) -> Option<Vec<f32>> {
        if !source_bpm.is_finite()
            || !project_bpm.is_finite()
            || source_bpm <= 0.0
            || project_bpm <= 0.0
        {
            return None;
        }
        let asset = self.assets.get(&id)?;
        if asset.samples.is_empty() {
            return None;
        }
        let ratio = (project_bpm / source_bpm).clamp(0.03125, 32.0);
        let output_len = ((asset.samples.len() as f64) / ratio).round();
        if !output_len.is_finite() || !(1.0..=16_000_000.0).contains(&output_len) {
            return None;
        }
        let output_len = output_len as usize;
        let mut output = vec![0.0; output_len];
        for (index, sample) in output.iter_mut().enumerate() {
            let position = index as f64 * ratio;
            let base = position.floor() as usize;
            if base + 1 >= asset.samples.len() {
                *sample = *asset.samples.last()?;
                continue;
            }
            let fraction = (position - base as f64) as f32;
            let a = asset.samples[base];
            let b = asset.samples[base + 1];
            *sample = if a.is_finite() && b.is_finite() {
                a + (b - a) * fraction
            } else {
                0.0
            };
        }
        Some(output)
    }
    pub fn asset_count(&self) -> usize {
        self.assets.len()
    }

    /// Returns the lightweight browser catalog without copying decoded audio.
    /// The UI and the preview engine therefore observe the same registered
    /// asset namespace while large sample buffers remain off the control API.
    pub fn catalog(&self) -> Vec<PreviewAudioCatalogEntry> {
        let mut entries: Vec<_> = self
            .assets
            .values()
            .map(|asset| {
                let size = fs::metadata(&asset.path)
                    .map(|meta| meta.len())
                    .unwrap_or(0);
                PreviewAudioCatalogEntry {
                    id: asset.id,
                    name: asset
                        .path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("Audio")
                        .to_owned(),
                    path: asset.path.to_string_lossy().into_owned(),
                    size,
                    sample_rate: asset.sample_rate,
                    frames: if asset.frame_count != 0 {
                        asset.frame_count
                    } else {
                        asset.samples.len() as u64
                    },
                    loaded: !asset.samples.is_empty(),
                    content_hash: asset.content_hash.clone(),
                }
            })
            .collect();
        entries.sort_by_key(|entry| entry.name.to_lowercase());
        entries
    }
}

fn push_decode_error_if_current(
    results: &Arc<Mutex<VecDeque<PreviewDecodeResult>>>,
    generation_counter: &Arc<AtomicU64>,
    generation: u64,
    message: &str,
) {
    if generation != generation_counter.load(Ordering::Acquire) {
        return;
    }
    let mut queue = results.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    queue.push_back(PreviewDecodeResult {
        generation,
        samples: Err(message.to_owned()),
    });
    push_bounded(&mut queue);
}

fn spawn_decode_worker(
    gate: &Arc<Mutex<WorkGate<PathBuf>>>,
    results: &Arc<Mutex<VecDeque<PreviewDecodeResult>>>,
    generation_counter: &Arc<AtomicU64>,
    decode_fn: PreviewDecodeFn,
    generation: u64,
    path: PathBuf,
) -> bool {
    let gate = gate.clone();
    let results = results.clone();
    let generation_counter = generation_counter.clone();
    std::thread::Builder::new()
        .name("hirari-preview-decode".to_owned())
        .spawn(move || {
            if generation == generation_counter.load(Ordering::Acquire) {
                let result = if !path.is_file() {
                    Err("audio file not found".to_owned())
                } else {
                    // A panic in the decoder (e.g. on a malformed file)
                    // must not unwind past the gate drain below: the
                    // claimed slot would leak forever and any parked
                    // pending decode would be stranded. Convert the
                    // panic into an ordinary decode error so it flows
                    // through the same generation-checked publish path,
                    // and the drain after this block always runs.
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        decode_fn(&path)
                    })) {
                        Ok(result) => result,
                        Err(_) => Err("preview decode panicked".to_owned()),
                    }
                };
                if generation == generation_counter.load(Ordering::Acquire) {
                    let mut queue =
                        results.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    queue.push_back(PreviewDecodeResult {
                        generation,
                        samples: result,
                    });
                    push_bounded(&mut queue);
                }
                // Superseded during decode: the PCM is dropped with
                // `result` instead of being queued for a caller that has
                // already moved on to a newer selection.
            }
            drain_decode_gate(gate, results, generation_counter, decode_fn);
        })
        .is_ok()
}

fn drain_decode_gate(
    gate: Arc<Mutex<WorkGate<PathBuf>>>,
    results: Arc<Mutex<VecDeque<PreviewDecodeResult>>>,
    generation_counter: Arc<AtomicU64>,
    decode_fn: PreviewDecodeFn,
) {
    loop {
        let next = {
            let mut gate = gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            gate.release(&generation_counter)
        };
        let Some((generation, path)) = next else {
            break;
        };
        if spawn_decode_worker(&gate, &results, &generation_counter, decode_fn, generation, path)
        {
            break;
        }
        push_decode_error_if_current(
            &results,
            &generation_counter,
            generation,
            "failed to start preview decode",
        );
        // Loop: release the slot transferred to the failed spawn and
        // drain any pending work that arrived meanwhile.
    }
}

fn push_scan_error_if_current(
    results: &Arc<Mutex<VecDeque<PreviewScanResult>>>,
    generation_counter: &Arc<AtomicU64>,
    generation: u64,
    message: &str,
) {
    if generation != generation_counter.load(Ordering::Acquire) {
        return;
    }
    let mut queue = results.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    queue.push_back(PreviewScanResult {
        generation,
        entries: Err(message.to_owned()),
    });
    push_bounded(&mut queue);
}

fn spawn_scan_worker(
    gate: &Arc<Mutex<WorkGate<PathBuf>>>,
    results: &Arc<Mutex<VecDeque<PreviewScanResult>>>,
    generation_counter: &Arc<AtomicU64>,
    scan_fn: PreviewScanFn,
    generation: u64,
    root: PathBuf,
) -> bool {
    let gate = gate.clone();
    let results = results.clone();
    let generation_counter = generation_counter.clone();
    std::thread::Builder::new()
        .name("hirari-preview-scan".to_owned())
        .spawn(move || {
            if generation == generation_counter.load(Ordering::Acquire) {
                let entries = if root.is_dir() {
                    // Same unwind-safety reasoning as the decode worker:
                    // a panicking scan must become an ordinary scan
                    // error (published through the generation check
                    // below if still current) and must always reach
                    // the gate drain, never leak its slot.
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        scan_fn(&root)
                    })) {
                        Ok(entries) => entries,
                        Err(_) => Err("preview scan panicked".to_owned()),
                    }
                } else {
                    Err("audio library is not a directory".to_owned())
                };
                if generation == generation_counter.load(Ordering::Acquire) {
                    let mut queue =
                        results.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    queue.push_back(PreviewScanResult { generation, entries });
                    push_bounded(&mut queue);
                }
            }
            drain_scan_gate(gate, results, generation_counter, scan_fn);
        })
        .is_ok()
}

fn drain_scan_gate(
    gate: Arc<Mutex<WorkGate<PathBuf>>>,
    results: Arc<Mutex<VecDeque<PreviewScanResult>>>,
    generation_counter: Arc<AtomicU64>,
    scan_fn: PreviewScanFn,
) {
    loop {
        let next = {
            let mut gate = gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            gate.release(&generation_counter)
        };
        let Some((generation, root)) = next else {
            break;
        };
        if spawn_scan_worker(&gate, &results, &generation_counter, scan_fn, generation, root) {
            break;
        }
        push_scan_error_if_current(
            &results,
            &generation_counter,
            generation,
            "failed to start preview scan",
        );
    }
}

#[derive(serde::Serialize, Clone, Debug)]
pub struct PreviewAudioCatalogEntry {
    pub id: u64,
    pub name: String,
    pub path: String,
    pub size: u64,
    pub sample_rate: f64,
    pub frames: u64,
    pub loaded: bool,
    pub content_hash: String,
}

fn collect_audio_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        let metadata = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if metadata.file_type().is_symlink() {
            continue;
        }
        if metadata.is_dir() {
            collect_audio_files(&path, out)?;
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| {
                matches!(
                    e.to_ascii_lowercase().as_str(),
                    "wav"
                        | "wave"
                        | "aif"
                        | "aiff"
                        | "flac"
                        | "mp3"
                        | "ogg"
                        | "oga"
                        | "m4a"
                        | "aac"
                )
            })
            .unwrap_or(false)
        {
            out.push(path);
        }
    }
    Ok(())
}

fn stable_asset_id(identity: &[u8], used: &mut std::collections::HashSet<u64>) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in identity {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let mut candidate = hash.max(1);
    while !used.insert(candidate) {
        candidate = candidate.wrapping_add(1).max(1);
    }
    candidate
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[path = "preview_audio_runtime_decode.rs"]
mod decode;
pub(crate) use decode::*;

#[cfg(test)]
#[path = "preview_audio_runtime_tests.rs"]
mod preview_audio_runtime_tests;
