

fn publish_audio(
    session: &TrackSession,
    rendered: RenderStorage,
    total_samples: u64,
    sample_rate: u32,
    cache_path: &[u8],
    wet: bool,
) -> bool {
    let frames = rendered.frames() as u64;
    let channels = rendered.channel_count();
    let audio = rendered.into_handle();
    // The store's publish generations stay 0/0 exactly as the dry FFI
    // publication always passed them; wet rides the store's own flag
    // (see `track_frozen_store`), not a generation slot.
    let accepted = unsafe {
        publish_frozen_wet_snapshot(
            session.frozen(),
            audio,
            channels,
            frames,
            total_samples,
            sample_rate,
            wet,
            cache_path.as_ptr(),
            cache_path.len(),
        )
    };
    if !accepted {
        unsafe { hirari_audio_buffer_storage_destroy(audio) };
    }
    accepted
}

/// Renders the freeze, streams it to `artifact` when one is given, and publishes
/// the snapshot under that path. A failed stream (cancel or IO error
/// mid-write), a failed wet-marker append, or a rejected publication leaves
/// neither an orphan file nor a half-published freeze behind: every failure
/// after the stream completes removes the file at `path`; a stream that
/// failed after its rename (post-rename dir-sync failure) also removes
/// it — `path` then holds this stream's unpublished content; and a
/// stream that failed before any rename removes the file only when this
/// stream created it (a pre-existing file the writer never replaced is
/// untouched). Either way the caller's unique render directory is empty
/// again and its `remove_dir` cleanup succeeds.
fn freeze_impl(
    ops: &HirariTrackFreezeHostOps,
    host: *mut c_void,
    track_id: u32,
    total_samples: u64,
    sample_rate: u32,
    artifact: Option<&[u8]>,
) -> bool {
    if total_samples == 0
        || !valid_freeze_sample_rate(sample_rate)
        || total_samples > MAX_FREEZE_SAMPLES
    {
        return false;
    }
    let artifact = match artifact {
        Some(path) => match absolute_path(path) {
            Some(absolute) => Some(absolute),
            None => return false,
        },
        None => None,
    };
    // A freeze render mutates processor state while producing its immutable
    // snapshot, so it must never overlap the live callback or another graph
    // hydration.
    let Some(_pin) = acquire(ops, host, track_id, true) else {
        return false;
    };
    render_and_publish(
        host,
        track_id,
        FreezeLength::Samples(total_samples),
        sample_rate,
        artifact,
        false,
        None,
    )
}

enum FreezeLength {
    Samples(u64),
    ProjectEnd { block_size: u32, tail_seconds: u64 },
    /// Padded range freeze of `[start, end)` plus a processor tail after
    /// `end`; see the module doc for the silence-before-start semantics.
    Range {
        start: u64,
        end: u64,
        tail_seconds: u64,
    },
}

fn render_and_publish(
    host: *mut c_void,
    track_id: u32,
    length: FreezeLength,
    sample_rate: u32,
    artifact: Option<Vec<u8>>,
    wet: bool,
    progress: Option<&FreezeProgress>,
) -> bool {
    let Some(session) = TrackSession::open(host, track_id) else {
        return false;
    };
    let runtime = session.runtime();
    let track = session.track();
    let expected_layout =
        progress.map(|_| unsafe { crate::layout_gather::project_layout_revision(host) });
    drop(session);
    let Some(playback) = (unsafe { FreezePlayback::new(host, track, track_id, sample_rate) })
    else {
        return false;
    };
    let (total_samples, silent_before) = match length {
        FreezeLength::Samples(samples) => (samples, 0),
        FreezeLength::ProjectEnd {
            block_size,
            tail_seconds,
        } => {
            let mut region_end = 0;
            if !unsafe { hirari_region_store_project_end(track, &mut region_end) } {
                return false;
            }
            let end = region_end.max(playback.track_end());
            let fallback = u64::from(block_size.max(1)) * 2;
            (
                if end == 0 {
                    fallback
                } else {
                    end.max(fallback)
                        .saturating_add(u64::from(sample_rate).saturating_mul(tail_seconds))
                },
                0,
            )
        }
        FreezeLength::Range {
            start,
            end,
            tail_seconds,
        } => {
            let tail_samples = u64::from(sample_rate).saturating_mul(tail_seconds);
            let Some(total) = range_freeze_total(start, end, tail_samples) else {
                return false;
            };
            (total, start)
        }
    };
    let Some(rendered) =
        render_offline(runtime, total_samples, &playback, progress, wet, silent_before)
    else {
        return false;
    };
    if let Some(path) = &artifact {
        let left = rendered.read_plane(0);
        let right = rendered.read_plane(1);
        if left.is_null() || right.is_null() {
            return false;
        }
        let frames = rendered.frames() as usize;
        let left = unsafe { std::slice::from_raw_parts(left, frames) };
        let right = unsafe { std::slice::from_raw_parts(right, frames) };
        let write_progress = |frames: usize| {
            progress.is_none_or(|job| job.update(85 + (frames as u64 * 14 / total_samples) as u8))
        };
        let artifact_path = os_path(path);
        // The streaming writer writes a temp sibling and renames it over
        // `path` only in `finish()`. The detailed outcome separates the
        // two failure shapes (round-35 P3): FailedBeforeRename (cancel/
        // IO mid-write — `path` still holds whatever was there before:
        // nothing in unique render directories, or a pre-existing file
        // an arbitrary-path caller supplied) from FailedAfterRename
        // (rename landed, parent-dir sync failed — `path` now holds
        // THIS stream's unpublished content).
        let artifact_existed_before = artifact_path.symlink_metadata().is_ok();
        match crate::export::write_freeze_audio_detailed(
            artifact_path,
            sample_rate,
            left,
            right,
            write_progress,
        ) {
            crate::export::FreezeAudioWrite::Completed => {}
            crate::export::FreezeAudioWrite::FailedAfterRename => {
                // This stream's own unpublished output replaced whatever
                // was at `path`: removing it is correct in both caller
                // shapes (unique-dir cleanup; arbitrary-path snapshot
                // must not point at unpublished content).
                let _ = std::fs::remove_file(artifact_path);
                return false;
            }
            crate::export::FreezeAudioWrite::FailedBeforeRename => {
                // Remove the artifact only when this stream created it: a
                // fresh file left by a post-rename sync failure would strand
                // the caller's unique render directory (its non-recursive
                // `remove_dir` cleanup on the Rejected outcome silently
                // fails on a non-empty directory — one leaked directory per
                // occurrence). A pre-existing file must survive: the writer
                // never renamed over it, and an existing snapshot may still
                // reference it. (The wet-marker and publish failures below
                // remove unconditionally because by then the stream has
                // completed and `path` holds this freeze's own output.)
                if !artifact_existed_before {
                    let _ = std::fs::remove_file(artifact_path);
                }
                return false;
            }
        }
        if wet && !append_wet_marker(path) {
            let _ = std::fs::remove_file(os_path(path));
            return false;
        }
    }
    // Serialize publication with MIDI edits, without holding their gate
    // during the render or disk write.
    let cache_path: &[u8] = artifact.as_deref().unwrap_or(&[]);
    let published = {
        let _midi_edit = crate::midi_note_edit::MidiEditGateGuard::lock();
        playback.notes_are_current()
            && progress.is_none_or(FreezeProgress::begin_publish)
            && publish(
                host,
                track_id,
                rendered,
                total_samples,
                sample_rate,
                cache_path,
                wet,
                Some(track),
                expected_layout,
            )
    };
    if published {
        return true;
    }
    if let Some(path) = &artifact {
        let _ = std::fs::remove_file(os_path(path));
    }
    false
}

/// Resolves a caller-supplied path the way `std::filesystem::absolute` did:
/// relative paths get the current directory prepended, nothing is canonicalised.
fn absolute_path(path: &[u8]) -> Option<Vec<u8>> {
    let resolved = std::path::absolute(os_path(path)).ok()?;
    if resolved.as_os_str().is_empty() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Some(resolved.into_os_string().into_vec())
    }
    #[cfg(not(unix))]
    {
        let text = resolved.to_string_lossy().into_owned();
        (!text.is_empty()).then(|| text.into_bytes())
    }
}

/// Chunk id marking a wet freeze artifact on disk. The project document
/// model (outside this host's ownership) carries frozen path/length/rate
/// but no wet flag, so the artifact itself carries it: `restore_from_file`
/// — the path project load, rollback and the restore edit all funnel
/// through — reads the marker back by walking RIFF chunks past `data`.
/// Dry artifacts are byte-identical to the historical writer output; only
/// wet artifacts gain this chunk (and the RIFF size to match).
const FREEZE_WET_CHUNK_ID: &[u8; 4] = b"hirw";

fn append_wet_marker(path: &[u8]) -> bool {
    use std::io::{Read, Seek, SeekFrom, Write};
    let Ok(mut file) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(os_path(path))
    else {
        return false;
    };
    let mut riff = [0u8; 4];
    let mut riff_size = [0u8; 4];
    if file.read_exact(&mut riff).is_err()
        || &riff != b"RIFF"
        || file.read_exact(&mut riff_size).is_err()
    {
        return false;
    }
    let declared = u64::from(u32::from_le_bytes(riff_size));
    let Ok(file_len) = file.seek(SeekFrom::End(0)) else {
        return false;
    };
    // One payload byte (the wet flag) plus its even-alignment pad byte.
    const MARKER_TOTAL: u64 = 8 + 1 + 1;
    if file_len != declared + 8 {
        return false;
    }
    let Ok(new_riff_size) = u32::try_from(declared + MARKER_TOTAL) else {
        return false;
    };
    if file.seek(SeekFrom::End(0)).is_err()
        || file.write_all(FREEZE_WET_CHUNK_ID).is_err()
        || file.write_all(&1u32.to_le_bytes()).is_err()
        || file.write_all(&[1u8, 0]).is_err()
        || file.seek(SeekFrom::Start(4)).is_err()
        || file.write_all(&new_riff_size.to_le_bytes()).is_err()
    {
        return false;
    }
    file.flush().is_ok()
}

/// Whether a freeze artifact carries the wet marker chunk. Walks chunk
/// headers only (payloads are seeked over), so a 512 MiB cache costs a
/// handful of reads. Any malformed header reads as dry — the historical
/// meaning — never as wet.
pub(crate) fn freeze_artifact_is_wet(path: &[u8]) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(os_path(path)) else {
        return false;
    };
    let mut header = [0u8; 12];
    if file.read_exact(&mut header).is_err()
        || &header[0..4] != b"RIFF"
        || &header[8..12] != b"WAVE"
    {
        return false;
    }
    let riff_size = u64::from(u32::from_le_bytes(header[4..8].try_into().unwrap()));
    let Ok(file_len) = file.seek(SeekFrom::End(0)) else {
        return false;
    };
    let bound = file_len.min(if riff_size == u32::MAX as u64 {
        file_len
    } else {
        riff_size + 8
    });
    let mut offset = 12u64;
    while offset + 8 <= bound {
        let mut chunk = [0u8; 8];
        if file.seek(SeekFrom::Start(offset)).is_err()
            || file.read_exact(&mut chunk).is_err()
        {
            return false;
        }
        let size = u64::from(u32::from_le_bytes(chunk[4..8].try_into().unwrap()));
        if &chunk[0..4] == FREEZE_WET_CHUNK_ID {
            if size == 0 {
                return false;
            }
            let mut flag = [0u8; 1];
            return file.read_exact(&mut flag).is_ok() && flag[0] == 1;
        }
        let Some(next) = offset
            .checked_add(8)
            .and_then(|end| end.checked_add(size))
            .and_then(|end| end.checked_add(size & 1))
        else {
            return false;
        };
        offset = next;
    }
    false
}

fn freeze_to_project_end_impl(
    ops: &HirariTrackFreezeHostOps,
    host: *mut c_void,
    track_id: u32,
    sample_rate: u32,
    tail_seconds: u64,
    artifact: Option<Vec<u8>>,
    wet: bool,
    progress: Option<&FreezeProgress>,
) -> bool {
    if !valid_freeze_sample_rate(sample_rate) {
        return false;
    }
    let Some(block_size) = ops.block_size else {
        return false;
    };
    let Some(_pin) = acquire(ops, host, track_id, true) else {
        return false;
    };
    let block_size = unsafe { block_size(host) };
    render_and_publish(
        host,
        track_id,
        FreezeLength::ProjectEnd {
            block_size,
            tail_seconds,
        },
        sample_rate,
        artifact,
        wet,
        progress,
    )
}

/// `host` is a live engine on the control thread.
pub(crate) unsafe fn freeze_project_end_to_file(
    host: *mut c_void,
    track_id: u32,
    sample_rate: u32,
    tail_seconds: u64,
    path: &str,
    wet: bool,
    progress: Option<&FreezeProgress>,
) -> bool {
    let Some(artifact) = absolute_path(path.as_bytes()).filter(|_| !path.is_empty()) else {
        return false;
    };
    host_ops().is_some_and(|ops| {
        freeze_to_project_end_impl(
            &ops,
            host,
            track_id,
            sample_rate,
            tail_seconds,
            Some(artifact),
            wet,
            progress,
        )
    })
}

fn freeze_range_impl(
    ops: &HirariTrackFreezeHostOps,
    host: *mut c_void,
    track_id: u32,
    sample_rate: u32,
    start: u64,
    end: u64,
    tail_seconds: u64,
    artifact: Option<Vec<u8>>,
    wet: bool,
    progress: Option<&FreezeProgress>,
) -> bool {
    if !valid_freeze_sample_rate(sample_rate) || range_freeze_total(start, end, 0).is_none() {
        return false;
    }
    let Some(_pin) = acquire(ops, host, track_id, true) else {
        return false;
    };
    render_and_publish(
        host,
        track_id,
        FreezeLength::Range {
            start,
            end,
            tail_seconds,
        },
        sample_rate,
        artifact,
        wet,
        progress,
    )
}

/// Padded freeze of `[start, end)` plus `tail_seconds` of processor tail
/// after `end`, streamed to `path` and published under it (see the module
/// doc for the silence-before-start semantics). `host` is a live engine on
/// the control thread.
pub(crate) unsafe fn freeze_range_to_file(
    host: *mut c_void,
    track_id: u32,
    sample_rate: u32,
    start: u64,
    end: u64,
    tail_seconds: u64,
    path: &str,
    wet: bool,
    progress: Option<&FreezeProgress>,
) -> bool {
    let Some(artifact) = absolute_path(path.as_bytes()).filter(|_| !path.is_empty()) else {
        return false;
    };
    host_ops().is_some_and(|ops| {
        freeze_range_impl(
            &ops,
            host,
            track_id,
            sample_rate,
            start,
            end,
            tail_seconds,
            Some(artifact),
            wet,
            progress,
        )
    })
}

fn freeze_to_file_impl(
    ops: &HirariTrackFreezeHostOps,
    host: *mut c_void,
    track_id: u32,
    path: &[u8],
    total_samples: u64,
    sample_rate: u32,
) -> bool {
    if path.is_empty() {
        return false;
    }
    freeze_impl(ops, host, track_id, total_samples, sample_rate, Some(path))
}

fn restore_from_file_impl(
    ops: &HirariTrackFreezeHostOps,
    host: *mut c_void,
    track_id: u32,
    path: &[u8],
    total_samples: u64,
    sample_rate: u32,
) -> bool {
    if path.is_empty()
        || total_samples == 0
        || !valid_freeze_sample_rate(sample_rate)
        || total_samples > MAX_FREEZE_SAMPLES
    {
        return false;
    }
    let Some(_pin) = acquire(ops, host, track_id, true) else {
        return false;
    };
    decode_freeze(path, total_samples, sample_rate).is_some_and(|rendered| {
        publish(
            host,
            track_id,
            rendered,
            total_samples,
            sample_rate,
            path,
            freeze_artifact_is_wet(path),
            None,
            None,
        )
    })
}

fn decode_freeze(path: &[u8], total_samples: u64, sample_rate: u32) -> Option<RenderStorage> {
    if path.is_empty()
        || !valid_freeze_sample_rate(sample_rate)
        || total_samples == 0
        || total_samples > MAX_FREEZE_SAMPLES
    {
        return None;
    }
    // Restoring reads the exact published artifact rather than re-rendering the
    // live graph: a plugin may be nondeterministic or have changed version since
    // the cache was produced. Rate agreement and length admission are enforced by
    // the Rust freeze reader, which widens a mono artifact to stereo.
    let rendered = RenderStorage::new(2, total_samples as u32)?;
    let decoded = unsafe {
        hirari_track_freeze_read_float32(
            path.as_ptr(),
            path.len(),
            sample_rate,
            total_samples,
            rendered.write_plane(0),
            rendered.write_plane(1),
        )
    };
    decoded.then_some(rendered)
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct FreezeCacheStamp {
    device: u64,
    inode: u64,
    size: u64,
    modified: std::time::SystemTime,
}

impl FreezeCacheStamp {
    fn read(path: &[u8]) -> Option<Self> {
        if path.is_empty() {
            return None;
        }
        let file = std::fs::metadata(os_path(path)).ok()?;
        let (device, inode) = file_identity(&file);
        file.is_file().then_some(Self {
            device,
            inode,
            size: file.len(),
            modified: file.modified().ok()?,
        })
    }
}

#[derive(Clone)]
struct FreezeHistoryState {
    render: FrozenHistoryRender,
    cache_stamp: Option<FreezeCacheStamp>,
}

impl FreezeHistoryState {
    fn cache_is_current(&self) -> bool {
        self.render.path.is_empty()
            || self.cache_stamp.as_ref().is_some_and(|expected| {
                FreezeCacheStamp::read(&self.render.path).as_ref() == Some(expected)
            })
    }
}

/// Apply one freeze state while the caller excludes format changes. Leave
/// audio running if a cold cache needs decoding, and drain callbacks only
/// for the final publication.
fn apply_freeze_history(
    engine: &crate::HirariUnifiedEngine,
    track_id: u32,
    state: Option<&FreezeHistoryState>,
) -> bool {
    let Some(ops) = host_ops() else { return false };
    let host = engine.host();
    let Some(state) = state else {
        return unfreeze_impl(&ops, host, track_id);
    };
    let render = &state.render;
    if engine.get_sample_rate().round() as u32 != render.sample_rate || !state.cache_is_current() {
        return false;
    }
    let hot = render.audio();
    let decoded = if hot.is_none() {
        let Some(audio) = decode_freeze(&render.path, render.total_samples, render.sample_rate)
        else {
            return false;
        };
        if !state.cache_is_current() {
            return false;
        }
        Some(audio)
    } else {
        None
    };
    let Some(_pin) = acquire(&ops, host, track_id, true) else {
        return false;
    };
    let Some(session) = TrackSession::open(host, track_id) else {
        return false;
    };
    let published = if let Some(audio) = hot {
        unsafe { republish_history_audio(session.frozen(), render, audio) }
    } else {
        decoded.is_some_and(|audio| {
            publish_audio(
                &session,
                audio,
                render.total_samples,
                render.sample_rate,
                &render.path,
                render.wet,
            )
        })
    };
    if published {
        unsafe { hirari_track_frozen_store_retire(session.frozen()) };
        session.mark_layout();
    }
    published
}

/// Outcome of a freeze edit recorded in undo history. The batch worker
/// needs the third variant to report honestly: a plain `false` cannot
/// distinguish "nothing was applied" from "applied, but neither the
/// history record nor its rollback succeeded".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FreezeEditOutcome {
    /// The edit applied and its history entry was recorded (or the edit
    /// changed no freeze state, so there was nothing to record).
    Recorded,
    /// The edit did not take effect: refused up front, failed, or
    /// rolled back after the history record failed.
    Rejected,
    /// The edit applied but stands without a history entry: either
    /// recording failed and rolling back failed too, or the post-edit
    /// history snapshot itself could not be captured. The track is
    /// left in its post-edit state with no undo entry, and
    /// `freeze_history_rejected` is set so the UI poll surfaces the
    /// divergence.
    AppliedUnrecorded,
}
