//! Track freeze rendering: admission, the offline render, the disk artifact
//! and the snapshot the audio thread reads.
//!
//! The engine supplies only the three things that physically live with it:
//! suspending and draining audio callbacks, pinning the track so its stores cannot be freed
//! mid-render, and its current block size. Walking the track's own Rust runtime
//! block by block, writing and reading the Float32 WAV artifact, publishing the
//! immutable snapshot and dropping it are all decided here.
//!
//! Every entry point runs on the control thread. The render never holds the
//! engine's tracks lock: the handles it works through belong to a track the pin
//! keeps alive, and that lock is taken only for one `TrackSession` at a time.
//!
//! Freeze capture variants (UI labels `DRY`/`WET`, named after the Render in
//! Place cycler but with freeze-specific tap points — do not conflate):
//! DRY (default) captures `process` output before the finalise stage, so
//! fader/pan/automation/EQ/VCA/PDC apply live on frozen playback; this is
//! the historical behaviour and every legacy entry point keeps it. WET
//! applies the same `finalize` the live graph runs to the capture block
//! (chunked through the work buffer; see `render_block`), baking the strip
//! into the snapshot, and marks the store wet so playback skips the strip
//! (see `track_runtime_impl`). RIP's DRY is the post-EQ pre-fader tap and
//! RIP's WET the post-fader work buffer; freeze DRY is pre-EQ (pre-finalise)
//! and freeze WET is exactly the live work buffer after finalize. Mute
//! gate: both captures run with `freeze_capture`, bypassing the live mute
//! gate exactly as dry capture always has; live playback of either kind
//! still honours mute, and a deactivated track captures silence in both.
//!
//! Range freeze semantics (padded, the only mapping the frozen store can
//! express): the store carries no start-offset field and frozen playback
//! indexes the snapshot by playhead directly (`hirari_audio_buffer_render_frozen`
//! copies from `playhead`), so a range freeze of `[start, end)` publishes a
//! snapshot of length `end + tail` whose samples before `start` are silence.
//! The offline render still walks the graph from playhead 0 (processors and
//! automation warm up exactly as in a full freeze), but `render_block` gates
//! every sample with playhead `< start` to zero, so regions there contribute
//! no audio to the snapshot; samples at/after `start` are the normal capture,
//! and the tail after `end` flushes processor decay. Playback past the
//! snapshot is silence, so outside `[start, end + tail)` a range-frozen track
//! is silent — the honest v1 for cycle-range freeze without a store offset.
//!
//! Sidechain staging: a target whose insert chain reads sidechain
//! detectors would otherwise capture whatever tap the last live block
//! published (stale, or silence if the gate was reset). `render_block`
//! therefore stages the whole closure feeding the target — detector
//! sources transitively, plus every track routed or sent into a source
//! (routing gains snapshotted at render build) — over the chunk's window
//! before the target processes, publishing through the same
//! `hirari_sidechain_engine_publish_source` the live graph walk uses (see
//! `FreezePlayback::stage_sidechain_sources` for the accumulation model:
//! one bounded walk per chunk in sub-chunk cadence, contributors and
//! detector sources rendering before the nodes they feed, route fanout
//! summed statelessly and send fanout into buses advanced through
//! freeze-local send-PDC kernels seeded from the live links (live delay
//! histories untouched) into later participants, cycle back-edges
//! contributing nothing). Participants render exactly as the live walk
//! renders them (mute, deactivation and a frozen snapshot honoured; the
//! target's own mute bypass is unchanged). The target's own routed-in
//! audio stays outside the capture, as before. Every participant
//! restarts its offline state at the render start and again at its end,
//! so the capture is deterministic from playhead zero and no offline
//! tail leaks into subsequent live playback.
include!("track_freeze_host/max_freeze_samples.rs");
include!("track_freeze_host/publish_audio.rs");
include!("track_freeze_host/edit_with_freeze_history_at_current_format.rs");
