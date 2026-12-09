//! MIDI staging + block state edits, split out of engine_block_host.rs.
use super::*;

/// Next bar-boundary accent for this block under the active meter:
/// `(samples until the accent, bar length in samples)`. The accent
/// schedule is derived per block from the tempo map's signature at
/// the playhead beat, so accents land on barlines in any meter
/// (including fractional bar lengths like 7/8). `(u64::MAX, 0)`
/// means no accent falls in this block.
fn meter_accent_schedule(
    tempo: *mut c_void,
    playhead: u64,
    sample_rate: f64,
    bpm: f64,
    frames: u32,
) -> (u64, u64) {
    const NONE: (u64, u64) = (u64::MAX, 0);
    if !(bpm.is_finite() && bpm > 0.0) || !(sample_rate.is_finite() && sample_rate > 0.0) {
        return NONE;
    }
    let beat = unsafe { hirari_tempo_map_samples_to_beats(tempo, playhead, sample_rate) };
    if !beat.is_finite() {
        return NONE;
    }
    let (mut segment_start, mut bar_len) = (0.0f64, 4.0f64);
    let (mut out_beat, mut out_num, mut out_den) = (0.0f64, 4u8, 4u8);
    if unsafe {
        hirari_tempo_map_get_signature_before(
            tempo,
            beat,
            &mut out_beat,
            &mut out_num,
            &mut out_den,
        )
    } && out_den > 0
    {
        segment_start = out_beat;
        bar_len = f64::from(out_num) * 4.0 / f64::from(out_den);
    }
    if !(bar_len > 0.0) || !bar_len.is_finite() {
        return NONE;
    }
    let rel = ((beat - segment_start) / bar_len).max(0.0);
    let mut next_bar_beat = segment_start + rel.floor() * bar_len;
    if beat - next_bar_beat > 1e-9 {
        next_bar_beat += bar_len;
    }
    let next_sample =
        unsafe { hirari_tempo_map_beats_to_samples(tempo, next_bar_beat, sample_rate) };
    let offset = next_sample.saturating_sub(playhead);
    if offset >= u64::from(frames) {
        return NONE;
    }
    let interval = (bar_len * (60.0 / bpm) * sample_rate).round();
    if !(interval >= 1.0) || interval > u64::MAX as f64 {
        return NONE;
    }
    (offset, interval as u64)
}

/// Multi-output aux-graph helpers (round-16 P1-1 remainder). Bindings
/// live in the contract registry keyed by this block state's address;
/// the routing kernel carries only main-pair edges, so the walk
/// applies aux edges itself: ordering here, solo/offline admission in
/// `should_process`, and the post-process tap in `walk_graph`.

/// Whether aux edges admit `track_id` past the kernel eligibility
/// decision: in a solo-in-place block the aux closure of the solo set
/// (both directions, like kernel route/send edges), and in an offline
/// stem render the bound source of the aux target. Pure over the
/// binding snapshot so the semantics are unit-testable without a
/// block state.
fn aux_edge_admits_track(
    bindings: &[crate::project_contracts::AuxOutputBinding],
    track_id: u32,
    any_solo: bool,
    solo_nodes: &[u32],
    offline_target_active: bool,
    offline_target_id: u32,
) -> bool {
    if offline_target_active && offline_target_id != 0 {
        return bindings.iter().any(|binding| {
            binding.source_track_id == track_id
                && binding.destination_track_id == offline_target_id
        });
    }
    if !any_solo || solo_nodes.is_empty() {
        return false;
    }
    let mut eligible: Vec<u32> = solo_nodes.to_vec();
    for _ in 0..bindings.len() + 1 {
        let mut grew = false;
        for binding in bindings {
            if eligible.contains(&binding.destination_track_id)
                && !eligible.contains(&binding.source_track_id)
            {
                eligible.push(binding.source_track_id);
                grew = true;
            }
            if eligible.contains(&binding.source_track_id)
                && !eligible.contains(&binding.destination_track_id)
            {
                eligible.push(binding.destination_track_id);
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    eligible.contains(&track_id)
}

/// Moves every bound destination after its source in the resolved
/// process order (stable single-element rotations, bounded passes so
/// chained aux bindings settle). The kernel order cannot know aux
/// edges — they carry no kernel route — so without this the tap could
/// sum into a destination the walk already passed, where the block's
/// staged work clear would erase it.
fn ensure_aux_process_order(
    order: &mut [u32],
    bindings: &[crate::project_contracts::AuxOutputBinding],
) {
    for _ in 0..bindings.len() + 1 {
        let mut moved = false;
        for binding in bindings {
            let (Some(source_pos), Some(dest_pos)) = (
                order.iter().position(|&id| id == binding.source_track_id),
                order
                    .iter()
                    .position(|&id| id == binding.destination_track_id),
            ) else {
                continue;
            };
            if dest_pos < source_pos {
                order[dest_pos..=source_pos].rotate_right(1);
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
}

/// Sums one staged aux plane into a destination work tap at `gain`,
/// sanitizing non-finite plane samples to silence (the bus
/// accumulate kernel's rule) so a corrupt plane can never poison the
/// destination block.
fn sum_aux_plane_into(
    dest_left: &mut [f32],
    dest_right: &mut [f32],
    src_left: &[f32],
    src_right: &[f32],
    gain: f32,
) {
    if !gain.is_finite() {
        return;
    }
    let frames = dest_left
        .len()
        .min(dest_right.len())
        .min(src_left.len())
        .min(src_right.len());
    for index in 0..frames {
        if src_left[index].is_finite() {
            dest_left[index] += src_left[index] * gain;
        }
        if src_right[index].is_finite() {
            dest_right[index] += src_right[index] * gain;
        }
    }
}

impl EngineBlockState {
    /// This engine's live aux bindings (empty-fast-path via the
    /// registry's atomic count, so unbound blocks never lock).
    pub(in crate::engine_block_host) fn aux_bindings_for_engine(
        &self,
    ) -> Vec<crate::project_contracts::AuxOutputBinding> {
        if crate::project_contracts::aux_output_binding_count() == 0 {
            return Vec::new();
        }
        crate::project_contracts::aux_output_bindings_for_engine(self as *const Self as usize)
    }

    /// Feeds each track's post-graph block into its one-block delayed routing
    /// edges, in published graph order.
    pub(in crate::engine_block_host) unsafe fn capture_feedback(&self, frames: u32, view: View) {
        for &track in view.active() {
            if track.is_null() {
                continue;
            }
            let Some(runtime) = self.runtime(track) else {
                continue;
            };
            let Some(tap) = runtime.work(frames) else {
                continue;
            };
            unsafe {
                hirari_routing_engine_capture_feedback(
                    self.routing,
                    runtime.track_id(),
                    tap.left,
                    tap.right,
                    frames,
                )
            };
        }
    }

    /// Publishes per-track linear peaks through the double buffer. The payload
    /// stays strictly aligned with the active track order, so a track that
    /// cannot hold the block keeps its slot at silence.
    pub(in crate::engine_block_host) unsafe fn publish_peaks(&self, frames: u32, view: View) {
        let flag = self.telemetry_lock.swap(true, Ordering::Acquire);
        debug_assert!(!flag, "the metering handoff must not re-enter the callback");
        let next = ((self.telemetry_active.load(Ordering::Relaxed) as usize) ^ 1) as isize;
        let telemetry = unsafe { &mut *self.telemetry.offset(next) };
        telemetry.count = view.active().len().min(MAX_TRACKS) as u32;
        let slots = telemetry.count as usize;
        let ids = unsafe { slice::from_raw_parts_mut(self.telemetry_ids, slots) };
        let lefts = unsafe { slice::from_raw_parts_mut(self.telemetry_left, slots) };
        let rights = unsafe { slice::from_raw_parts_mut(self.telemetry_right, slots) };
        ids.fill(0);
        lefts.fill(std::ptr::null());
        rights.fill(std::ptr::null());
        for slot in 0..slots {
            let Some(&track) = view.active().get(slot) else {
                continue;
            };
            if track.is_null() {
                continue;
            }
            let Some(runtime) = self.runtime(track) else {
                continue;
            };
            let Some(tap) = runtime.work(frames) else {
                continue;
            };
            ids[slot] = runtime.track_id();
            lefts[slot] = tap.left;
            rights[slot] = tap.right;
        }
        unsafe {
            hirari_mixer_track_peaks(
                self.mixer_telemetry,
                ids.as_ptr(),
                lefts.as_ptr(),
                rights.as_ptr(),
                telemetry.count,
                frames,
                telemetry.peaks_left.as_mut_ptr(),
                telemetry.peaks_right.as_mut_ptr(),
            )
        };
        telemetry.version += 1;
        self.telemetry_active.store(next as u32, Ordering::Release);
        self.telemetry_lock.store(false, Ordering::Release);
    }

    /// The metronome belongs to the rendered monitor signal, not to a track
    /// node, so it is injected here and left for the master limiter to trim.
    /// Returns whether the click is part of this block.
    pub(in crate::engine_block_host) unsafe fn render_metronome(
        &self,
        frames: u32,
        playhead: u64,
        sample_rate: f64,
        playing: bool,
    ) -> bool {
        let block = frames as usize;
        let scratch = unsafe { &mut *self.click };
        scratch[0][..block].fill(0.0);
        scratch[1][..block].fill(0.0);
        if !playing || !unsafe { hirari_metronome_is_enabled(self.metronome) } {
            return false;
        }
        let bpm = hirari_tempo_map_get_current_bpm(self.tempo) as f64;
        let (next_accent_in, accent_interval) =
            meter_accent_schedule(self.tempo, playhead, sample_rate, bpm, frames);
        unsafe {
            hirari_metronome_process(
                self.metronome,
                self.click(0),
                self.click(1),
                frames,
                playhead,
                sample_rate,
                bpm,
                next_accent_in,
                accent_interval,
            )
        };
        true
    }

    pub(in crate::engine_block_host) fn find_track(
        &self,
        track_id: u32,
        view: View,
    ) -> Option<*mut c_void> {
        view.active()
            .iter()
            .copied()
            .filter(|&track| !track.is_null())
            .find(|&track| {
                self.runtime(track)
                    .is_some_and(|runtime| runtime.track_id() == track_id)
            })
    }

    /// Control Room is strictly device monitoring: speaker trim and DIM are
    /// never baked into an offline master or stem render.
    pub(in crate::engine_block_host) unsafe fn render_control_room(
        &self,
        planes: *const *mut f32,
        channel_count: u32,
        off: u32,
        frames: u32,
        talkback_offset: u32,
        view: View,
    ) {
        if hirari_bounce_offline_active(self.bounce) != 0 {
            return;
        }
        let planes = unsafe { slice::from_raw_parts(planes, channel_count as usize) };
        let offset = off as usize;
        let active_cue_bus = unsafe { hirari_control_room_active_cue_bus(self.control_room) };
        let mut cue = unsafe { hirari_control_room_active_cue_output(self.control_room) };
        let dedicated_pair = cue >= 2;
        let cue_available = cue + 1 < channel_count;
        if !cue_available {
            cue = 0;
        }
        let index = cue as usize;
        if active_cue_bus != 0 && (!dedicated_pair || cue_available) {
            if let Some(bus) = self.find_track(active_cue_bus, view) {
                let bus_state = self.bus_state(bus);
                if let Some(runtime) = self.runtime(bus).filter(|_| !bus_state.is_null()) {
                    if let Some(tap) = runtime.work(frames) {
                        unsafe {
                            hirari_control_room_mix_cue(
                                tap.left,
                                tap.right,
                                self.click(0) as *const f32,
                                self.click(1) as *const f32,
                                planes[index].add(offset),
                                planes[index + 1].add(offset),
                                frames,
                                hirari_control_room_active_cue_gain(self.control_room),
                                hirari_control_room_active_cue_click(self.control_room),
                            )
                        };
                    }
                }
            }
        }
        let talkback = unsafe {
            hirari_input_blocks_take_talkback(self.input_blocks, talkback_offset, frames)
        };
        if dedicated_pair {
            // Keep the Main control-room monitor live while a selected Cue feeds
            // its own output pair; talkback stays on that pair so it cannot leak
            // into the control-room mix.
            unsafe {
                hirari_control_room_process_monitor_state(
                    self.control_room,
                    planes[0].add(offset),
                    planes[1].add(offset),
                    std::ptr::null(),
                    frames,
                );
            }
        }
        if !dedicated_pair || cue_available {
            unsafe {
                hirari_control_room_process_monitor_state(
                    self.control_room,
                    planes[index].add(offset),
                    planes[index + 1].add(offset),
                    talkback,
                    frames,
                )
            };
        }
    }

    /// Graph eligibility for one track, read through the routing kernel the
    /// engine's solo and offline-target state feeds.
    pub(in crate::engine_block_host) fn should_process(
        &self,
        track: *mut c_void,
        gating: &Gating,
    ) -> bool {
        let Some(runtime) = self.runtime(track) else {
            return false;
        };
        let kernel_admits = if !gating.offline_target_active && gating.any_solo {
            // Solo-in-place: admit the solo closure (contributors and
            // supported returns) instead of only solo-carrying tracks.
            unsafe {
                hirari_routing_engine_solo_eligible(
                    self.routing,
                    runtime.track_id(),
                    gating.solo_nodes.as_ptr(),
                    gating.solo_count as usize,
                )
            }
        } else {
            unsafe {
                hirari_routing_engine_should_process(
                    self.routing,
                    runtime.track_id(),
                    gating.offline_target_active,
                    gating.offline_target_id,
                    gating.any_solo,
                    self.solo(track),
                )
            }
        };
        if kernel_admits {
            return true;
        }
        // Aux edges are invisible to the kernel closure above: admit a
        // bound source whose aux destination is soloed/targeted and a
        // bound destination whose source is soloed (the send-return
        // precedent), so soloing a plug-in track keeps its aux returns
        // audible and an aux stem render feeds from its source. Mute
        // and deactivation still gate inside `process_accumulated`.
        let bindings = self.aux_bindings_for_engine();
        if bindings.is_empty() {
            return false;
        }
        aux_edge_admits_track(
            &bindings,
            runtime.track_id(),
            gating.any_solo,
            &gating.solo_nodes[..gating.solo_count as usize],
            gating.offline_target_active,
            gating.offline_target_id,
        )
    }

    /// Publishes one block's tempo and playback state, then empties every work
    /// buffer so upstream tracks accumulate into a known-zero tap.
    pub(in crate::engine_block_host) unsafe fn stage_tracks(
        &self,
        frames: u32,
        view: View,
        playing: bool,
    ) {
        let bpm = unsafe { hirari_tempo_map_get_current_bpm(self.tempo) } as f64;
        for &track in view.active() {
            if track.is_null() {
                continue;
            }
            if let Some(runtime) = self
                .runtime(track)
                .filter(|runtime| runtime.work(frames).is_some())
            {
                runtime.stage(frames, bpm, playing);
            }
        }
    }

    /// Feedback edges are explicitly delayed by one engine block. They are
    /// injected before any graph node runs, so a cycle cannot recurse on the
    /// current block or allocate on the audio thread.
    pub(in crate::engine_block_host) unsafe fn inject_feedback(&self, frames: u32, view: View) {
        for &track in view.active() {
            if track.is_null() {
                continue;
            }
            let Some(runtime) = self.runtime(track) else {
                continue;
            };
            let Some(tap) = runtime.work(frames) else {
                continue;
            };
            unsafe {
                hirari_routing_engine_inject_feedback(
                    self.routing,
                    runtime.track_id(),
                    tap.left,
                    tap.right,
                    frames,
                )
            };
        }
    }

    /// Feeds the live driver input into the selected monitor track before graph
    /// processing. The staged planes were copied by the driver callback, so this
    /// path performs no allocation or locking.
    ///
    /// This is the monitoring predicate: the track's stored tri-state
    /// (`TrackRuntime::input_monitor_mode`, Auto/In/Off — Off never,
    /// In always, Auto only while armed/recording) gates the feed here.
    /// Armed is the channel strip's record-arm flag; recording is this
    /// session's recording reservation on the bounce session. The single
    /// focus in the input store still selects which one track's pair is
    /// staged, exactly as before this gate existed.
    pub(in crate::engine_block_host) unsafe fn feed_monitor_input(
        &self,
        frames: u32,
        monitor_offset: u32,
        view: View,
    ) {
        let monitor =
            unsafe { hirari_input_blocks_take_monitor(self.input_blocks, monitor_offset, frames) };
        if monitor.left.is_null() {
            return;
        }
        let Some(track) = self.find_track(monitor.track_id, view) else {
            return;
        };
        if let Some(runtime) = self.runtime(track) {
            let armed =
                unsafe { hirari_channel_strip_is_record_armed(self.storage(track, STORAGE_STRIP)) };
            let recording = hirari_bounce_recording_reserved(self.bounce) != 0;
            if !runtime.input_monitor_audible(armed, recording) {
                return;
            }
            runtime.add_input(
                monitor.left.cast_const(),
                monitor.right.cast_const(),
                frames,
            );
        }
    }

    /// Publishes the destination table one fanout call reads, in graph order.
    /// The scratch it lives in is bound once, so no block allocates.
    pub(in crate::engine_block_host) unsafe fn publish_destinations(
        &self,
        frames: u32,
        view: View,
        gating: &Gating,
    ) -> usize {
        let table = unsafe { &mut *self.destinations };
        let mut count = 0usize;
        for &track in view.active() {
            if track.is_null() {
                continue;
            }
            let Some(runtime) = self.runtime(track) else {
                continue;
            };
            let (channels, channel_count) = runtime.work_channels(frames);
            if channels.is_null() {
                continue;
            }
            let bus_state = self.bus_state(track);
            table[count] = RoutingTrackDestination {
                id: runtime.track_id(),
                can_process: u8::from(self.should_process(track, gating)),
                is_bus: u8::from(!bus_state.is_null()),
                channel_count,
                work_channels: channels,
                bus_context: bus_state,
            };
            count += 1;
        }
        count
    }

    /// Applies one processed track's normal routes and parallel bus sends.
    /// With an offline stem target active, every non-target track routes its
    /// normal output into the discard sink so the master window ends up
    /// holding only the target's tap; send edges still fan out (they may feed
    /// the target).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::engine_block_host) unsafe fn route_to_next_stages(
        &self,
        runtime: &TrackRuntime,
        gating: &Gating,
        master_left: *mut f32,
        master_right: *mut f32,
        stem_sink: *mut [[f32; MAX_BLOCK_FRAMES]; 2],
        destinations: &[RoutingTrackDestination],
        frames: u32,
    ) {
        let (master_left, master_right) = if gating.offline_target_active
            && gating.offline_target_id != 0
            && runtime.track_id() != gating.offline_target_id
            && !stem_sink.is_null()
        {
            let sink = unsafe { &mut *stem_sink };
            (sink[0].as_mut_ptr(), sink[1].as_mut_ptr())
        } else {
            (master_left, master_right)
        };
        // Cue buses are isolated monitor sources. Their Send inputs and insert
        // chain run normally, but their signal is selected only at the Control
        // Room boundary, never summed into the Main mix.
        if !gating.offline_target_active
            && unsafe { hirari_control_room_is_cue_bus(self.control_room, runtime.track_id()) }
        {
            return;
        }
        if gating.offline_target_active
            && gating.offline_target_id != 0
            && runtime.track_id() == gating.offline_target_id
        {
            let tap = if hirari_bounce_pre_fader(self.bounce) != 0 {
                runtime.pre_fader(frames)
            } else if hirari_bounce_include_inserts(self.bounce) == 0 {
                runtime.pre_insert(frames)
            } else {
                runtime.work(frames)
            };
            if let Some(tap) = tap {
                unsafe {
                    hirari_audio_add_sanitized_stereo(
                        master_left,
                        master_right,
                        tap.left.cast_const(),
                        tap.right.cast_const(),
                        frames,
                    )
                };
            }
            return;
        }
        let send_pre = runtime.send_pre(frames);
        let send_post = runtime.send_post(frames);
        let (send_pre_left, send_pre_right) = send_pre.map_or((ptr::null(), ptr::null()), |tap| {
            (tap.left.cast_const(), tap.right.cast_const())
        });
        let (send_post_left, send_post_right) = send_post
            .map_or((ptr::null(), ptr::null()), |tap| {
                (tap.left.cast_const(), tap.right.cast_const())
            });
        let (source_channels, source_channel_count) = runtime.work_channels(frames);
        // One state-owned scratch pair is reused for each sequential Send edge;
        // delay histories live in the routing kernel and nothing here allocates.
        let scratch = unsafe { &mut *self.send_pdc };
        unsafe {
            hirari_routing_engine_process_track_fanout(
                self.routing,
                runtime.track_id(),
                source_channels.cast(),
                source_channel_count,
                send_pre_left,
                send_pre_right,
                send_post_left,
                send_post_right,
                runtime.delay_samples(),
                destinations.as_ptr(),
                destinations.len(),
                master_left,
                master_right,
                scratch[0].as_mut_ptr(),
                scratch[1].as_mut_ptr(),
                frames,
                MAX_BUS_FRAMES as u32,
                Some(add_bus_pre_fx as BusPreFxAdd),
            );
        }
    }

    /// The discard sink every non-target track routes into while an offline
    /// stem target isolates one track.
    pub(in crate::engine_block_host) fn stem_sink(&self) -> *mut [[f32; MAX_BLOCK_FRAMES]; 2] {
        self.stem_sink
    }

    /// Walks the graph in resolved process order: upstream tracks have already
    /// accumulated into this node's work buffer, so the node renders what it was
    /// given, publishes itself as a sidechain source and fans out.
    pub(in crate::engine_block_host) unsafe fn walk_graph(
        &self,
        frames: u32,
        playhead: u64,
        sample_rate: u32,
        generation: u64,
        view: View,
        gating: &Gating,
        master_left: *mut f32,
        master_right: *mut f32,
        destinations: &[RoutingTrackDestination],
    ) {
        let ids = unsafe { &mut *self.graph_ids };
        let mut id_count = 0usize;
        for &track in view.active() {
            if track.is_null() {
                continue;
            }
            if let Some(runtime) = self.runtime(track) {
                ids[id_count] = runtime.track_id();
                id_count += 1;
            }
        }
        let order = unsafe { &mut *self.process_order };
        let mut order_count = 0u32;
        if !unsafe {
            hirari_routing_engine_resolve_process_order(
                self.routing,
                ids.as_ptr(),
                id_count,
                order.as_mut_ptr(),
                order.len(),
                &mut order_count,
            )
        } {
            // A graph the topology cannot order still renders in published
            // order rather than dropping every track's block.
            order_count = id_count as u32;
            order[..id_count].copy_from_slice(&ids[..id_count]);
        }
        // Aux bindings: snapshot once for the block, fix the resolved
        // order so every destination walks after its source (see
        // `ensure_aux_process_order`), and sample the staged-plane
        // publish sequence the tap's freshness gate compares against.
        let aux_bindings = self.aux_bindings_for_engine();
        let aux_min_sequence = if aux_bindings.is_empty() {
            0
        } else {
            ensure_aux_process_order(&mut order[..order_count as usize], &aux_bindings);
            crate::plugin_sandbox_host::chain::current_staged_aux_sequence()
        };
        for index in 0..order_count as usize {
            let Some(track) = self.find_track(order[index], view) else {
                continue;
            };
            if !self.should_process(track, gating) {
                continue;
            }
            let Some(runtime) = self.runtime(track) else {
                continue;
            };
            let Some(work) = runtime.work(frames) else {
                continue;
            };
            let bus_state = self.bus_state(track);
            if !bus_state.is_null() && frames != 0 && frames <= MAX_BUS_FRAMES as u32 {
                unsafe { hirari_bus_audio_read(bus_state, work.left, work.right, frames, false) };
            }
            // Refresh the sidechain gate handle so sandbox workers fetch
            // this block's published sources during the track pass.
            runtime.set_sidechain_gate(self.sidechain);
            // The graph publishes the node it just rendered whether or not the
            // chain ran: a muted or frozen track still owns its bus stage and
            // still feeds downstream sidechain and Send edges.
            let export_pre_insert = gating.offline_target_active
                && gating.offline_target_id == runtime.track_id()
                && hirari_bounce_pre_fader(self.bounce) == 0
                && hirari_bounce_include_inserts(self.bounce) == 0;
            let processed = runtime.process_accumulated(frames, playhead, export_pre_insert);
            // Aux tap: the source's insert chain just ran, so any
            // sandbox slot published this block's staged aux planes
            // during `process_accumulated` (a false return — muted,
            // deactivated, frozen — never reached the chain and the
            // freshness gate in `copy_staged_aux_plane` refuses any
            // older publish). Sum each bound bus into its destination
            // aux track before that track's own step: bus destinations
            // accumulate into the pre-FX stage the walk reads at their
            // step, other destinations sum into the staged work tap.
            if processed && !aux_bindings.is_empty() && frames != 0 {
                self.tap_aux_outputs(
                    runtime.track_id(),
                    &aux_bindings,
                    aux_min_sequence,
                    frames,
                    view,
                );
            }
            if !bus_state.is_null() && frames != 0 && frames <= MAX_BUS_FRAMES as u32 {
                unsafe {
                    hirari_bus_audio_replace_post(
                        bus_state,
                        work.left.cast_const(),
                        work.right.cast_const(),
                        frames,
                    )
                };
            }
            let (pre_left, pre_right) = runtime
                .pre_insert(frames)
                .map_or((ptr::null(), ptr::null()), |tap| {
                    (tap.left.cast_const(), tap.right.cast_const())
                });
            let (post_left, post_right) = runtime
                .pre_fader(frames)
                .map_or((ptr::null(), ptr::null()), |tap| {
                    (tap.left.cast_const(), tap.right.cast_const())
                });
            unsafe {
                hirari_sidechain_engine_publish_source(
                    self.sidechain,
                    runtime.track_id(),
                    pre_left,
                    pre_right,
                    post_left,
                    post_right,
                    work.left.cast_const(),
                    work.right.cast_const(),
                    frames,
                    sample_rate,
                    generation,
                );
            }
            self.route_to_next_stages(
                runtime,
                gating,
                master_left,
                master_right,
                self.stem_sink(),
                destinations,
                frames,
            );
        }
    }

    /// Sums this source track's bound aux planes into their
    /// destination tracks for the current block. Called immediately
    /// after the source's `process_accumulated` (its chain just
    /// published any collected planes) and before the destination's
    /// own walk step (order is fixed by `ensure_aux_process_order`).
    ///
    /// Bus destinations (aux tracks are bus tracks) accumulate into
    /// the pre-FX bus stage — the same stage sends land in via
    /// `add_bus_pre_fx` — because the destination step's
    /// `hirari_bus_audio_read` copies that stage over the work tap,
    /// which would erase a direct work-buffer sum. Non-bus
    /// destinations have no stage, so they sum into the work tap the
    /// destination's `process_accumulated` is about to render (its
    /// regions add on top, its inserts/fader then apply — exactly how
    /// upstream route accumulation feeds a track). Frames past the
    /// sandbox block cap carry no staged planes (the worker pipeline
    /// refuses them) and skip, never replay.
    pub(in crate::engine_block_host) unsafe fn tap_aux_outputs(
        &self,
        source_track_id: u32,
        bindings: &[crate::project_contracts::AuxOutputBinding],
        min_sequence: u64,
        frames: u32,
        view: View,
    ) {
        if frames as usize > crate::plugin_sandbox_host::MAX_FRAMES {
            return;
        }
        let frame_count = frames as usize;
        for binding in bindings
            .iter()
            .filter(|binding| binding.source_track_id == source_track_id)
        {
            let Some(dest_track) = self.find_track(binding.destination_track_id, view) else {
                continue;
            };
            let Some(dest_runtime) = self.runtime(dest_track) else {
                continue;
            };
            // The click scratch is zero-filled by `render_metronome`
            // every block before any read, so borrowing it between the
            // source step and its fanout is safe.
            let (left_scratch, right_scratch) = (self.click(0), self.click(1));
            let (src_left, src_right) = unsafe {
                (
                    slice::from_raw_parts_mut(left_scratch, frame_count),
                    slice::from_raw_parts_mut(right_scratch, frame_count),
                )
            };
            let copied = crate::plugin_sandbox_host::chain::copy_staged_aux_plane(
                binding.source_track_id,
                binding.plugin_index,
                (binding.source_bus_index - 1) as usize,
                min_sequence,
                src_left,
                src_right,
            );
            if !copied {
                continue;
            }
            let dest_bus_state = self.bus_state(dest_track);
            if !dest_bus_state.is_null() {
                let _ = unsafe {
                    crate::bus_audio::hirari_bus_audio_accumulate(
                        dest_bus_state,
                        left_scratch.cast_const(),
                        right_scratch.cast_const(),
                        frames,
                        binding.gain,
                    )
                };
            } else if let Some(work) = dest_runtime.work(frames) {
                let (dest_left, dest_right) = unsafe {
                    (
                        slice::from_raw_parts_mut(work.left, frame_count),
                        slice::from_raw_parts_mut(work.right, frame_count),
                    )
                };
                sum_aux_plane_into(dest_left, dest_right, src_left, src_right, binding.gain);
            }
        }
    }
}

#[cfg(test)]
mod aux_graph_tests {
    use super::*;

    fn binding(source: u32, plugin: u32, bus: u32, dest: u32) -> crate::project_contracts::AuxOutputBinding {
        crate::project_contracts::AuxOutputBinding {
            engine_key: 1,
            source_track_id: source,
            plugin_index: plugin,
            source_bus_index: bus,
            destination_track_id: dest,
            gain: 1.0,
        }
    }

    #[test]
    fn aux_solo_closure_admits_both_directions_and_chains() {
        let bindings = [binding(10, 0, 1, 20), binding(20, 0, 1, 30)];
        // Soloed source admits its aux destination, and the chain
        // beyond it (fixpoint), but nothing unrelated.
        assert!(aux_edge_admits_track(&bindings, 20, true, &[10], false, 0));
        assert!(aux_edge_admits_track(&bindings, 30, true, &[10], false, 0));
        // Soloed destination admits its bound source (upstream
        // contributor precedent).
        assert!(aux_edge_admits_track(&bindings, 10, true, &[20], false, 0));
        assert!(aux_edge_admits_track(&bindings, 10, true, &[30], false, 0));
        // No solo anywhere admits nothing extra.
        assert!(!aux_edge_admits_track(&bindings, 20, false, &[], false, 0));
        assert!(!aux_edge_admits_track(&bindings, 99, true, &[10], false, 0));
        // An empty solo set never reaches this helper (kernel admits
        // all), and the helper stays closed.
        assert!(!aux_edge_admits_track(&bindings, 20, true, &[], false, 0));
    }

    #[test]
    fn aux_offline_target_admits_only_the_bound_source() {
        let bindings = [binding(10, 0, 1, 20), binding(10, 0, 2, 21)];
        assert!(aux_edge_admits_track(&bindings, 10, false, &[], true, 20));
        assert!(aux_edge_admits_track(&bindings, 10, false, &[], true, 21));
        // Rendering the source stem must not admit its aux returns.
        assert!(!aux_edge_admits_track(&bindings, 20, false, &[], true, 10));
        // Unrelated targets admit nothing.
        assert!(!aux_edge_admits_track(&bindings, 10, false, &[], true, 99));
    }

    #[test]
    fn aux_order_fix_moves_destinations_after_sources() {
        let bindings = [binding(10, 0, 1, 20), binding(20, 0, 1, 30)];
        let mut order = [30_u32, 99, 20, 10];
        ensure_aux_process_order(&mut order, &bindings);
        let position = |id: u32| order.iter().position(|&x| x == id).unwrap();
        assert!(position(10) < position(20), "source before aux: {order:?}");
        assert!(position(20) < position(30), "chained aux last: {order:?}");
        assert_eq!(order.len(), 4, "order fix never drops a track");

        // Already-ordered and absent-track bindings are no-ops.
        let mut ordered = [10_u32, 20, 30];
        ensure_aux_process_order(&mut ordered, &bindings);
        assert_eq!(ordered, [10, 20, 30]);
        let absent = [binding(777, 0, 1, 888)];
        ensure_aux_process_order(&mut ordered, &absent);
        assert_eq!(ordered, [10, 20, 30]);
    }

    #[test]
    fn aux_plane_sum_applies_gain_and_sanitizes_non_finite() {
        let mut dest_left = [0.5f32, 0.0, 1.0];
        let mut dest_right = [0.0f32, -0.5, 0.25];
        sum_aux_plane_into(
            &mut dest_left,
            &mut dest_right,
            &[0.25, f32::NAN, f32::INFINITY],
            &[-0.25, 0.125, f32::NEG_INFINITY],
            2.0,
        );
        assert_eq!(dest_left, [1.0, 0.0, 1.0], "non-finite contributes silence");
        assert_eq!(dest_right, [-0.5, -0.25, 0.25]);
        // A non-finite gain (registry refuses these; belt and braces)
        // sums nothing.
        sum_aux_plane_into(&mut dest_left, &mut dest_right, &[1.0; 3], &[1.0; 3], f32::NAN);
        assert_eq!(dest_left, [1.0, 0.0, 1.0]);
        // Length mismatch sums only the common window.
        sum_aux_plane_into(&mut dest_left[..1], &mut dest_right[..1], &[1.0; 3], &[1.0; 3], 1.0);
        assert_eq!(dest_left, [2.0, 0.0, 1.0]);
    }
}
