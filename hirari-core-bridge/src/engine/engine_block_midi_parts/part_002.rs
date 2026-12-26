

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
