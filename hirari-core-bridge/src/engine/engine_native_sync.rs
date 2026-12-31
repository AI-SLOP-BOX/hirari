//! Structural change publishers for the unified engine, split out of
//! engine_native_core.rs.
use super::*;

/// Test-only fault seam: a forced `hirari_engine_block_prepare_tracks`
/// status consulted by [`effective_prepare_status`]. Compiled out of
/// production builds, so it cannot change shipped behavior; tests use it to
/// prove a failed preparation propagates as `false` instead of panicking.
#[cfg(test)]
thread_local! {
    static FORCED_PREPARE_STATUS: std::cell::Cell<u8> = std::cell::Cell::new(0);
}

/// The preparation status the caller acts on. Identity outside tests; under
/// `cfg(test)` a non-zero forced status replaces the real one.
fn effective_prepare_status(real_status: u8) -> u8 {
    #[cfg(test)]
    {
        let forced = FORCED_PREPARE_STATUS.with(|status| status.get());
        if forced != 0 {
            return forced;
        }
    }
    real_status
}

/// Rescales one sample-domain position between device rates, rounding to
/// the nearest frame so beat boundaries that are exact at both rates stay
/// exact. Saturates instead of wrapping on overflow.
fn rescaled_position(samples: u64, old_rate: f64, new_rate: f64) -> u64 {
    let scaled = samples as f64 * (new_rate / old_rate);
    if !scaled.is_finite() || scaled >= u64::MAX as f64 {
        u64::MAX
    } else if scaled <= 0.0 {
        0
    } else {
        scaled.round() as u64
    }
}

/// Preserves the musical (beats/seconds) transport position across a device
/// sample-rate change. The block stores the playhead — and the cycle region,
/// which is sample-domain too (`cycle_start_sample` end to end) — as frame
/// counts at the rate the graph was last prepared for, so a bare rate swap
/// would keep the raw count and drift every beat position. Scaling by
/// `new_rate / old_rate` keeps the same instant on the timeline.
///
/// Callers must run this inside the quiesced format transaction, after the
/// callbacks have joined and before the new rate is published: a refused
/// prepare (invalid format, freeze lock held, bounce render active) never
/// reaches here, so it leaves every position untouched. The cycle is stored before the
/// playhead so a callback-side loop rewind racing the stores can only land
/// on a rescaled cycle start, which the playhead store then supersedes.
///
/// The bounce worker's `offline_playhead` is deliberately not rescaled: it
/// is a private render clock re-seeded from the live playhead at every
/// bounce handoff, not the user-visible transport position. `prepare_to_play`
/// refuses while a bounce render owns the graph, so a rate swap can never
/// strand that clock in the old rate's units mid-render.
///
/// The cycle length is scaled directly rather than rescaling both bounds:
/// point-scaling makes the length depend on the start's fractional
/// alignment (a 3-frame cycle at frame 3 grows to 4 frames on a
/// 48 kHz → 44.1 kHz → 48 kHz round trip, and repeated switches keep
/// re-inflating it), while length scaling round-trips small cycles exactly
/// and keeps beat-aligned regions exact at the standard rates. The scaled
/// end can land up to one frame from the point-scaled position — the
/// accepted trade for length stability. At the saturation corner (scaled
/// start == `u64::MAX`, where no non-empty cycle can start) the cycle is
/// cleared to its disabled sentinel instead of being left at its old-rate
/// bounds, and the prepare still proceeds: this synthetic edge alone never
/// fails a format change.
///
/// # Safety
/// `block` must come from `hirari_engine_block_create` and no callback may
/// be rendering (the caller joins callbacks first).
unsafe fn rescale_transport_for_rate(block: *mut c_void, old_rate: f64, new_rate: f64) {
    if !old_rate.is_finite()
        || old_rate <= 0.0
        || !new_rate.is_finite()
        || new_rate <= 0.0
        || old_rate == new_rate
    {
        return;
    }
    unsafe {
        let playhead = crate::engine_block_host::hirari_engine_block_playhead(block);
        let cycle_start = crate::engine_block_host::hirari_engine_block_cycle_start(block);
        let cycle_end = crate::engine_block_host::hirari_engine_block_cycle_end(block);
        let loop_enabled = crate::engine_block_host::hirari_engine_block_loop_enabled(block);
        if cycle_end > cycle_start {
            let start = rescaled_position(cycle_start, old_rate, new_rate);
            let adopted = if start == u64::MAX {
                // Saturation corner: no non-empty cycle can start at
                // `u64::MAX` (`set_cycle` refuses start >= end and no end
                // exists past MAX), so the honest representation is no
                // cycle. The store cannot hold the canonical empty (0, 0)
                // pair — only its initial state does — so adopt the
                // smallest disabled range at the origin instead:
                // `loop_enabled == 0` is the operative off state the block
                // head gates on, and overwriting both bounds leaves no
                // stale old-rate pair behind under the new format. The
                // playhead rescale below still runs; prepare proceeds.
                log_post(1, 0x1, "Rescale: saturated cycle region cleared at u64::MAX.");
                crate::engine_block_host::hirari_engine_block_set_cycle(block, 0, 1, 0)
            } else {
                // Length scaling with a one-frame floor: a non-empty
                // original cycle stays non-empty at any lower rate, and
                // `start < MAX` makes the saturating end strictly greater.
                let scaled_len =
                    rescaled_position(cycle_end - cycle_start, old_rate, new_rate).max(1);
                let end = start.saturating_add(scaled_len);
                crate::engine_block_host::hirari_engine_block_set_cycle(block, start, end, loop_enabled)
            };
            if adopted == 0 {
                // Unreachable by construction (both branches build a
                // non-empty range), but never silently keep the stale
                // old-rate pair if the store ever refuses one: disable
                // looping, the canonical off state, and say so.
                crate::engine_block_host::hirari_engine_block_set_loop(block, 0);
                log_post(1, 0x1, "Rescale: cycle update refused; looping disabled.");
            }
        }
        crate::engine_block_host::hirari_engine_block_set_playhead(
            block,
            rescaled_position(playhead, old_rate, new_rate),
        );
    }
}

#[cfg(test)]
impl HirariUnifiedEngine {
    /// Arms the fault seam above for the current thread. Pass 0 to disarm.
    pub(crate) fn set_forced_prepare_status_for_test(&self, status: u8) {
        FORCED_PREPARE_STATUS.with(|forced| forced.set(status));
    }
}

impl HirariUnifiedEngine {
    pub fn mark_project_layout_changed(&self) {
        let block = self.block();
        unsafe {
            crate::engine_track::hirari_layout_revision_mark(
                crate::engine_block_host::hirari_engine_block_layout_revision(block),
            );
        }
    }

    /// Requests an all-notes-off reconcile and preview-voice reset on the
    /// next live block (MIDI Panic).
    pub fn request_midi_panic(&self) {
        crate::engine_block_host::request_live_midi_reconciliation(self.block());
    }

    /// One ordered control walk owned by the project loader: identity to
    /// `sync_structural_changes`, named so an audit can find the load path.
    pub fn sync_structure_after_load(&self) {
        self.sync_structural_changes();
    }

    /// One ordered control walk, owned by Rust: the bus slots the graph
    /// occupies, the routing rebuild, the snapshot publication and the solved
    /// PDC offsets.
    pub fn sync_structural_changes(&self) {
        let _lock = self.lock_tracks();
        let block = self.block();
        unsafe {
            crate::engine_track_table::hirari_engine_sync_structure(
                self.track_table(),
                self.handle(H_BUS_SYSTEM),
                self.handle(H_ROUTING),
                self.handle(H_PDC),
                crate::engine_block_host::hirari_engine_block_generation(block),
            );
        }
        log_post(0, 0x1, "Structural Sync: Topology Rebuilt.");
    }

    /// Renders one bounded block into a wrapped buffer view.
    ///
    /// # Safety
    /// `output` must address `size` writable frames behind `offset` per
    /// channel, as produced by the audio-buffer wrap.
    pub(crate) unsafe fn process_block(&self, output: *mut c_void, offset: u32, size: u32) {
        let _denormal = DenormalGuard::enter();
        unsafe { crate::engine_block_host::process_engine_block(self.block(), output, offset, size) };
    }

    /// Renders one device callback, slicing an oversized buffer into bounded
    /// engine blocks. The slices reuse the caller's memory: no allocation on
    /// the audio path.
    ///
    /// # Safety
    /// `buffers` must address `num_channels` valid plane pointers covering
    /// `num_samples` frames.
    pub(crate) unsafe fn process_block_direct(&self, buffers: *mut *mut f32, num_channels: u32, num_samples: u32) {
        let block = self.block();
        let input_blocks = self.handle(H_INPUT_BLOCKS);
        unsafe {
            crate::engine_block_host::hirari_engine_block_callback_enter(block);
        }
        struct CallbackGuard(*mut c_void);
        impl Drop for CallbackGuard {
            fn drop(&mut self) {
                unsafe {
                    crate::engine_block_host::hirari_engine_block_callback_leave(self.0);
                }
            }
        }
        let _guard = CallbackGuard(block);

        let valid_input = !buffers.is_null()
            && num_channels >= 2
            && num_channels <= 32
            && num_samples > 0
            && num_samples <= MAX_AUDIO_BLOCK_SIZE
            && !unsafe { *buffers.add(0) }.is_null()
            && !unsafe { *buffers.add(1) }.is_null();
        if !valid_input {
            // The caller does not provide the actual allocation length. When
            // the declared block size is invalid, writing even a bounded
            // prefix could overrun a shorter external buffer. Fail closed
            // without touching memory whose extent cannot be proven here.
            unsafe {
                crate::engine_input_block::hirari_input_blocks_end_talkback(input_blocks);
            }
            return;
        }
        for channel in 0..num_channels {
            if unsafe { *buffers.add(channel as usize) }.is_null() {
                return;
            }
        }
        if unsafe { crate::engine_block_host::hirari_engine_block_is_shutdown(block) } != 0 {
            unsafe {
                let silence = self.handle(H_CALLBACK_WRAP);
                let _ = crate::audio_buffer_ops::hirari_audio_buffer_storage_wrap_channels(
                    silence, buffers, num_channels, num_samples,
                );
                crate::audio_buffer_ops::hirari_audio_buffer_storage_clear(
                    silence, 0, num_samples,
                );
                crate::engine_input_block::hirari_input_blocks_end_talkback(input_blocks);
            }
            return;
        }
        // The track work buffers and the sandbox protocol are prepared for
        // bounded engine blocks. A host/device callback may legally be larger
        // than that bound, so feed the same external buffer in bounded slices
        // rather than silently skipping every track whose prepared buffer is
        // smaller. The wrap view is preallocated with the session bag: the
        // slices reuse the caller's planes and nothing is allocated on the
        // realtime thread here.
        let wrap = self.handle(H_CALLBACK_WRAP);
        unsafe {
            let _ = crate::audio_buffer_ops::hirari_audio_buffer_storage_wrap_channels(
                wrap, buffers, num_channels, num_samples,
            );
        }
        let sample_rate = self.get_sample_rate();
        let started = std::time::Instant::now();
        let mut offset: u32 = 0;
        while offset < num_samples {
            // Rust owns the engine block cap, the transport and the
            // cycle-boundary split, including the rewind a playhead that
            // reached the loop end needs.
            let plan = unsafe {
                crate::engine_block_host::hirari_engine_block_chunk_plan(
                    block,
                    num_samples - offset,
                )
            };
            if (plan >> 32) != 0 {
                continue;
            }
            let chunk = plan as u32;
            if chunk == 0 {
                continue;
            }
            unsafe { self.process_block(wrap, offset, chunk) };
            offset += chunk;
        }
        if sample_rate.is_finite() && sample_rate > 0.0 && num_samples > 0 {
            let elapsed = started.elapsed().as_secs_f64();
            let budget = f64::from(num_samples) / sample_rate;
            let load = (elapsed / budget) as f32;
            unsafe {
                crate::engine_block_host::hirari_engine_block_publish_dsp_load(block, load);
            }
        }
        unsafe {
            crate::engine_input_block::hirari_input_blocks_end_monitor(input_blocks);
            crate::engine_input_block::hirari_input_blocks_end_talkback(input_blocks);
        }
    }

    /// The whole device format transaction: validity gate, quiesce, format
    /// swap, graph preparation and the structural rebuild. A sample-rate
    /// change rescales the sample-domain transport positions (playhead and
    /// cycle) by `new_rate / old_rate` under the same quiesce, so the
    /// musical position survives; a refused prepare (invalid format or the
    /// freeze lock held) returns before the swap and touches nothing.
    /// Returns false without the structural rebuild when the format is
    /// invalid, track preparation fails, a freeze render currently holds
    /// the freeze/format lock, or a bounce render owns the graph, so
    /// callers report the failure instead of running on a graph prepared
    /// for a different format.
    pub fn prepare_to_play(&self, sample_rate: f64, block_size: u32) -> bool {
        // A failed device negotiation must not advance the audio configuration
        // generation or partially replace the currently valid preparation
        // state. The rate/block bounds live in Rust (audio_config_rules.rs).
        if !crate::audio_config_rules::hirari_audio_format_valid(sample_rate, block_size) {
            return false;
        }
        // Same fail-closed refusal as the freeze/format try_lock below,
        // keyed on the existing bounce-ownership flag the block head
        // already uses to exclude live callbacks: while an offline render
        // owns the graph, its `offline_playhead` stays in the old rate's
        // units (deliberately not rescaled), so a format swap here would
        // strand the render. Refusing before any generation bump or
        // rescale leaves the valid preparation untouched for a retry once
        // the render ends.
        if crate::bounce_driver::hirari_bounce_offline_active(
            self.handle(crate::engine_session::H_BOUNCE_SESSION),
        ) != 0
        {
            return false;
        }
        // Fail closed instead of blocking on the freeze/format lock: a freeze
        // worker holds it for its whole render, so a blocking lock here would
        // stall the control/UI thread for minutes — and freeze-cancel runs on
        // that same thread, so it could never interrupt the render it waits
        // on. Refusing before any generation bump or format swap leaves the
        // currently valid preparation untouched; callers surface the false as
        // a retryable refusal (cf. `edit_with_freeze_history`).
        let Some(_format) = self.freeze_format.try_lock() else {
            return false;
        };
        // Close callback admission before waiting for in-flight callbacks.
        let block = self.block();
        unsafe {
            crate::engine_block_host::hirari_engine_block_set_config_transition(block, 1);
        }
        struct TransitionGuard(*mut c_void);
        impl Drop for TransitionGuard {
            fn drop(&mut self) {
                unsafe {
                    crate::engine_block_host::hirari_engine_block_set_config_transition(
                        self.0, 0,
                    );
                }
            }
        }
        let _guard = TransitionGuard(block);
        unsafe {
            crate::engine_block_host::hirari_engine_block_join_callbacks(block);
        }
        {
            let _lock = self.lock_tracks();
            // Deferred Track objects are intentionally retained until
            // shutdown. prepareToPlay may race with a device callback that
            // still has the previous published snapshot, so transport state is
            // not a reclamation proof.
            unsafe {
                // Read the outgoing rate before publishing the new one and
                // rescale the transport positions to match. This rides with
                // the format swap: if track preparation below fails, the
                // device rate has still changed, so the positions must
                // already be in the new rate's units — and a retry at the
                // same rate then rescales by 1 (no double conversion),
                // while a retry at the old rate scales exactly back.
                let old_rate =
                    crate::engine_block_host::hirari_engine_block_device_sample_rate(block);
                rescale_transport_for_rate(block, old_rate, sample_rate);
                // Tempo anchors ride the same recorded-rate authority:
                // the map scales from its own recorded rate (a no-op
                // at the already-authored rate, so a load followed by
                // prepare cannot double-scale). Result ignored —
                // the rate was validated above and transport
                // saturation likewise never gates prepare.
                let _ = crate::tempo::hirari_tempo_map_rescale_for_sample_rate(
                    self.handle(H_TEMPO),
                    sample_rate,
                );
                crate::engine_block_host::hirari_engine_block_set_device_format(
                    block, sample_rate, block_size,
                );
                crate::engine_block_host::hirari_engine_block_bump_generation(block);
                crate::engine_block_host::hirari_engine_block_clear_midi_events(block);
                crate::master_limiter::hirari_master_limiter_prepare(
                    self.handle(H_MASTER_LIMITER),
                    sample_rate,
                );
                crate::master_meter::hirari_master_meter_prepare(
                    self.handle(H_METER),
                    sample_rate,
                );
            }
            // One Rust walk over the track table: a freeze the new rate cannot
            // replay is dropped and retired with the layout marked, the
            // track's blocks and DSP retune, and a work block that reached the
            // new length re-offers its taps to the sidechain graph at this
            // generation. Any non-zero status (2 is an impossible size and 3
            // an exhausted allocation) is an honest preparation failure:
            // report false to the caller rather than panicking across the
            // bridge or publishing a structural rebuild for a graph that did
            // not prepare.
            let status = unsafe {
                crate::engine_block_host::hirari_engine_block_prepare_tracks(block)
            };
            if effective_prepare_status(status) != 0 {
                return false;
            }
        }
        // sync_structural_changes takes the graph lock itself. Never call it
        // while the preparation lock is held.
        self.sync_structural_changes();
        true
    }

    /// Starts or stops the transport. Stopping also reclaims retired region
    /// generations once the callback is quiescent.
    pub fn set_playing(&self, playing: bool) {
        let block = self.block();
        unsafe {
            crate::engine_block_host::hirari_engine_block_set_playing(
                block,
                u8::from(playing),
            );
        }
        if !playing {
            // The callback is quiescent once transport is stopped. Reclaim old
            // immutable region generations on the control thread only.
            unsafe {
                crate::engine_block_host::hirari_engine_block_join_callbacks(block);
            }
            let _lock = self.lock_tracks();
            let tracks = self.published_tracks_live_locked();
            for track in tracks {
                crate::region_store::hirari_region_store_trim_retired(track);
            }
        }
    }
}

impl AudioEngine {
    /// The project loader broadcasts one structural rebuild after its silent
    /// (no-undo, no-walk) plugin restores.
    pub fn sync_structure_after_load(&self) {
        self.engine.sync_structure_after_load();
    }
}

#[cfg(test)]
mod prepare_to_play_try_lock_tests {
    fn generation(core: &crate::HirariUnifiedEngine) -> u64 {
        unsafe { crate::engine_block_host::hirari_engine_block_generation(core.block()) }
    }

    #[test]
    fn prepare_to_play_refuses_promptly_while_the_freeze_format_lock_is_held() {
        let _guard = crate::tests::native_engine_test_guard();
        let engine = crate::new_audio_engine_offline();
        let core = engine.get_core();
        let before = generation(core);

        // Hold the freeze/format lock as the freeze worker does for its whole
        // render, then run the prepare on a deadline thread: a blocking lock
        // would never answer inside the timeout, a refused try_lock answers
        // false at once.
        let format = core.freeze_format.lock();
        let host = core.host() as usize;
        let (tx, rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            // SAFETY: mirrors the freeze worker's host-pointer handoff. On
            // the expected path the result is received (and the thread
            // joined below) while `engine` still owns the core.
            let core = unsafe { &*(host as *const crate::HirariUnifiedEngine) };
            let _ = tx.send(core.prepare_to_play(48_000.0, 256));
        });
        let refused = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("prepare_to_play blocked on the freeze-format lock");
        assert!(!refused, "prepare must refuse while a freeze holds the lock");
        assert_eq!(
            generation(core),
            before,
            "a refused prepare must not advance the audio configuration generation"
        );
        drop(format);
        assert!(thread.join().is_ok());
        assert!(
            core.prepare_to_play(48_000.0, 256),
            "prepare succeeds once the freeze-format lock is released"
        );
        assert_ne!(generation(core), before);
    }

    #[test]
    fn prepare_to_play_refuses_while_a_bounce_render_owns_the_graph() {
        let _guard = crate::tests::native_engine_test_guard();
        let engine = crate::new_audio_engine_offline();
        let core = engine.get_core();
        assert!(core.prepare_to_play(44_100.0, 256));
        let before = generation(core);

        // Arm the existing offline-ownership flag on its real seam: a
        // freeze reservation sets `freezing`, which
        // `hirari_bounce_offline_active` reports exactly as it does for a
        // bounce render holding `offline_active` between its begin and end.
        let bounce = core.handle(crate::engine_session::H_BOUNCE_SESSION);
        let session = crate::bounce_driver::bounce_session(bounce)
            .expect("the engine owns a bounce session");
        let reservation = session
            .reserve_freeze()
            .expect("a fresh engine accepts the reservation");
        assert_ne!(
            crate::bounce_driver::hirari_bounce_offline_active(bounce),
            0,
            "the fixture must arm the bounce-active flag prepare reads"
        );

        assert!(
            !core.prepare_to_play(48_000.0, 256),
            "prepare must refuse while an offline render owns the graph"
        );
        assert_eq!(
            generation(core),
            before,
            "a refused prepare must not advance the audio configuration generation"
        );
        assert_eq!(
            unsafe {
                crate::engine_block_host::hirari_engine_block_device_sample_rate(core.block())
            },
            44_100.0,
            "a refused prepare must not publish the new rate"
        );

        drop(reservation);
        assert!(
            core.prepare_to_play(48_000.0, 256),
            "prepare succeeds once the render releases the graph"
        );
        assert_ne!(generation(core), before);
    }
}

#[cfg(test)]
mod prepare_to_play_position_tests {
    use crate::engine_block_host::{
        hirari_engine_block_cycle_end, hirari_engine_block_cycle_start,
        hirari_engine_block_device_sample_rate, hirari_engine_block_generation,
        hirari_engine_block_loop_enabled, hirari_engine_block_playhead,
        hirari_engine_block_set_cycle, hirari_engine_block_set_playhead,
    };

    fn playhead(core: &crate::HirariUnifiedEngine) -> u64 {
        unsafe { hirari_engine_block_playhead(core.block()) }
    }

    fn set_playhead(core: &crate::HirariUnifiedEngine, samples: u64) {
        unsafe { hirari_engine_block_set_playhead(core.block(), samples) }
    }

    fn cycle(core: &crate::HirariUnifiedEngine) -> (u64, u64, u8) {
        let block = core.block();
        unsafe {
            (
                hirari_engine_block_cycle_start(block),
                hirari_engine_block_cycle_end(block),
                hirari_engine_block_loop_enabled(block),
            )
        }
    }

    fn set_cycle(core: &crate::HirariUnifiedEngine, start: u64, end: u64, enabled: u8) {
        unsafe {
            assert_eq!(
                hirari_engine_block_set_cycle(core.block(), start, end, enabled),
                1,
                "fixture cycle must be adopted"
            );
        }
    }

    fn device_rate(core: &crate::HirariUnifiedEngine) -> f64 {
        unsafe { hirari_engine_block_device_sample_rate(core.block()) }
    }

    fn generation(core: &crate::HirariUnifiedEngine) -> u64 {
        unsafe { hirari_engine_block_generation(core.block()) }
    }

    /// At the default 120 BPM, beat 8 sits at exactly 4 seconds: 176400
    /// frames at 44.1 kHz, 192000 at 48 kHz, 384000 at 96 kHz. The stopped
    /// transport must keep both the sample value (rescaled) and the beat
    /// position (exact) across the full round trip.
    #[test]
    fn sample_rate_changes_preserve_the_stopped_playhead_in_beats() {
        let _guard = crate::tests::native_engine_test_guard();
        let engine = crate::new_audio_engine_offline();
        let core = engine.get_core();
        assert!(core.prepare_to_play(44_100.0, 256));
        set_playhead(core, 176_400);
        assert_eq!(engine.samples_to_beats(playhead(core)), 8.0);

        for (rate, expected_samples) in [
            (48_000.0, 192_000u64),
            (96_000.0, 384_000),
            (48_000.0, 192_000),
            (44_100.0, 176_400),
        ] {
            assert!(core.prepare_to_play(rate, 256), "prepare at {rate}");
            assert_eq!(device_rate(core), rate);
            assert_eq!(
                playhead(core),
                expected_samples,
                "playhead frames rescaled for {rate}"
            );
            assert_eq!(
                engine.samples_to_beats(playhead(core)),
                8.0,
                "beat position preserved exactly at {rate}"
            );
        }

        // A same-rate prepare (only the block size moves) rescales by 1.
        assert!(core.prepare_to_play(44_100.0, 512));
        assert_eq!(playhead(core), 176_400);
    }

    /// The cycle region is sample-domain like the playhead, so it rescales
    /// with it — here while the transport flag is playing, which the
    /// quiesce inside prepare makes safe (no callback is in flight).
    #[test]
    fn sample_rate_changes_preserve_the_playing_playhead_and_cycle() {
        let _guard = crate::tests::native_engine_test_guard();
        let engine = crate::new_audio_engine_offline();
        let core = engine.get_core();
        assert!(core.prepare_to_play(44_100.0, 256));
        // Beats 4..8 at 120 BPM / 44.1 kHz, playhead on beat 6.
        set_cycle(core, 88_200, 176_400, 1);
        set_playhead(core, 132_300);
        assert_eq!(engine.samples_to_beats(playhead(core)), 6.0);

        core.set_playing(true);
        assert!(core.prepare_to_play(48_000.0, 256));
        assert_eq!(playhead(core), 144_000, "playing playhead rescaled");
        assert_eq!(
            engine.samples_to_beats(playhead(core)),
            6.0,
            "playing beat position preserved exactly"
        );
        assert_eq!(
            cycle(core),
            (96_000, 192_000, 1),
            "cycle region rescaled with the loop flag kept"
        );
        assert_eq!(engine.samples_to_beats(cycle(core).0), 4.0);
        assert_eq!(engine.samples_to_beats(cycle(core).1), 8.0);
        core.set_playing(false);

        // And back down, transport stopped again.
        assert!(core.prepare_to_play(44_100.0, 256));
        assert_eq!(playhead(core), 132_300);
        assert_eq!(cycle(core), (88_200, 176_400, 1));
    }

    /// Both refusal gates — the freeze/format try_lock and the format
    /// validity check — must leave playhead, cycle, generation and the
    /// published device rate exactly as they were; only a prepare that
    /// actually swaps the format may rescale.
    #[test]
    fn a_refused_prepare_leaves_the_transport_position_untouched() {
        let _guard = crate::tests::native_engine_test_guard();
        let engine = crate::new_audio_engine_offline();
        let core = engine.get_core();
        assert!(core.prepare_to_play(44_100.0, 256));
        set_cycle(core, 88_200, 176_400, 1);
        set_playhead(core, 176_400);
        let before_generation = generation(core);

        let format = core.freeze_format.lock();
        assert!(
            !core.prepare_to_play(48_000.0, 256),
            "prepare refuses while a freeze holds the format lock"
        );
        assert_eq!(playhead(core), 176_400);
        assert_eq!(cycle(core), (88_200, 176_400, 1));
        assert_eq!(generation(core), before_generation);
        assert_eq!(device_rate(core), 44_100.0);
        drop(format);

        assert!(!core.prepare_to_play(0.0, 256), "invalid format refuses");
        assert_eq!(playhead(core), 176_400);
        assert_eq!(cycle(core), (88_200, 176_400, 1));
        assert_eq!(generation(core), before_generation);
        assert_eq!(device_rate(core), 44_100.0);

        assert!(core.prepare_to_play(48_000.0, 256));
        assert_eq!(playhead(core), 192_000);
        assert_eq!(cycle(core), (96_000, 192_000, 1));
    }

    /// Synthetic saturation corner: upscaling a cycle that ends at
    /// `u64::MAX` saturates its start to MAX, where no non-empty cycle can
    /// start. The prepare must still succeed (the playhead rescales) and
    /// the cycle must be cleared to the disabled sentinel — never left
    /// holding its stale old-rate bounds under the new format.
    #[test]
    fn a_saturated_cycle_is_cleared_instead_of_left_at_the_old_rate() {
        let _guard = crate::tests::native_engine_test_guard();
        let engine = crate::new_audio_engine_offline();
        let core = engine.get_core();
        assert!(core.prepare_to_play(44_100.0, 256));
        set_cycle(core, u64::MAX - 1, u64::MAX, 1);
        set_playhead(core, 44_100);

        assert!(
            core.prepare_to_play(48_000.0, 256),
            "the synthetic edge alone must not fail the prepare"
        );
        assert_eq!(device_rate(core), 48_000.0);
        assert_eq!(playhead(core), 48_000, "playhead still rescaled");
        assert_eq!(
            cycle(core),
            (0, 1, 0),
            "saturated cycle cleared to the disabled sentinel, no stale bounds"
        );
    }

    /// Length-based scaling: point-scaling both bounds grows this cycle to
    /// 4 frames on the first 48 kHz return (end 6 rounds up to 7 there)
    /// and keeps re-inflating it on repeated switches; scaling the length
    /// round-trips it — and a 1-frame cycle — exactly at both rates.
    #[test]
    fn a_three_frame_cycle_survives_repeated_rate_round_trips() {
        let _guard = crate::tests::native_engine_test_guard();
        let engine = crate::new_audio_engine_offline();
        let core = engine.get_core();
        assert!(core.prepare_to_play(48_000.0, 256));
        set_cycle(core, 3, 6, 1);

        for _ in 0..8 {
            assert!(core.prepare_to_play(44_100.0, 256));
            assert_eq!(cycle(core), (3, 6, 1), "three frames at 44.1 kHz");
            assert!(core.prepare_to_play(48_000.0, 256));
            assert_eq!(cycle(core), (3, 6, 1), "back to three frames at 48 kHz");
        }

        set_cycle(core, 3, 4, 1);
        assert!(core.prepare_to_play(44_100.0, 256));
        assert_eq!(cycle(core), (3, 4, 1), "one frame at 44.1 kHz");
        assert!(core.prepare_to_play(48_000.0, 256));
        assert_eq!(cycle(core), (3, 4, 1), "back to one frame at 48 kHz");
    }
}
