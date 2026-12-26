

impl FreezePlayback<'_> {

    /// Handles must belong to the same live engine and outlive the render.
    pub(crate) unsafe fn new(
        host: *mut c_void,
        track: *mut c_void,
        track_id: u32,
        sample_rate: u32,
    ) -> Option<Self> {
        let state = block(crate::engine_session::handle_of_host(
            host,
            crate::engine_session::H_ENGINE_BLOCK,
        ))?;
        let store = unsafe {
            state
                .midi_snapshots
                .cast::<crate::midi_note_edit::MidiSnapshotStore>()
                .as_ref()
        }?;
        let mut playback = Self {
            state,
            host,
            track,
            track_id,
            sample_rate: f64::from(sample_rate),
            notes: store.pin_snapshot()?,
            sidechain_sources: Vec::new(),
            participants: Vec::new(),
            outbound: std::collections::HashMap::new(),
            send_pdc_kernels: std::collections::HashMap::new(),
        };
        playback.resolve_participants();
        Some(playback)
    }

    /// Every track id in the live table, read under the tracks lock (the
    /// guard drops before any session opens, since sessions take the same
    /// non-recursive lock). Empty when the graph cannot be pinned: the
    /// routed closure then degrades to detector edges among the sidechain
    /// sources themselves.
    fn candidate_track_ids(&self) -> Vec<u32> {
        let Some(guard) = crate::track_session::GraphLock::acquire(self.host) else {
            return Vec::new();
        };
        let count = unsafe { hirari_engine_track_count(self.state.track_table) };
        let pointers = unsafe { hirari_engine_track_ptrs(self.state.track_table) };
        if pointers.is_null() || count == 0 {
            return Vec::new();
        }
        let _ = &guard;
        let mut ids: Vec<u32> = Vec::new();
        for &track in unsafe { slice::from_raw_parts(pointers, count) } {
            if track.is_null() {
                continue;
            }
            if let Some(runtime) = self.state.runtime(track) {
                let id = runtime.track_id();
                if id != 0 && !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        ids.sort_unstable();
        ids
    }

    /// Collects everything the staged walk must render, as one combined
    /// inbound closure over the target:
    ///
    /// - the target expands over sidechain detector edges only (its own
    ///   routed-in audio stays outside the capture, as before);
    /// - every other participant expands over detector edges *and*
    ///   routed/sent edges (route or send gain > 0 in the routing kernel,
    ///   snapshotted here), because a contributor's own routed-in audio
    ///   and detector feeds shape what it fans out;
    /// - sidechain inbound comes from the gate slots the sandbox delivery
    ///   path reads, so a link registered without its persistent route
    ///   record still stages.
    ///
    /// The visited set bounds the closure at one render per track, so a
    /// routing cycle cannot loop or duplicate a participant; the walk
    /// order below falls back to discovery order for a stuck cycle
    /// remainder. The target is never a participant, even if an edge
    /// points back at it.
    fn resolve_participants(&mut self) {
        use std::collections::{HashMap, HashSet, VecDeque};
        let candidates = self.candidate_track_ids();
        let mut combined: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut detector_sources: HashSet<u32> = HashSet::new();
        let mut outbound: HashMap<u32, Vec<FreezeRoutedEdge>> = HashMap::new();
        let mut visited: HashSet<u32> = HashSet::from([self.track_id]);
        let mut discovery: Vec<u32> = Vec::new();
        let mut queue: VecDeque<(u32, bool)> = VecDeque::from([(self.track_id, false)]);
        while let Some((destination, expand_routed)) = queue.pop_front() {
            let mut inbound: Vec<u32> = Vec::new();
            for source in freeze_destination_sources(self.state.sidechain, destination) {
                if source != 0 && source != destination {
                    detector_sources.insert(source);
                    if !inbound.contains(&source) {
                        inbound.push(source);
                    }
                }
            }
            if expand_routed {
                for &candidate in &candidates {
                    if candidate == 0 || candidate == destination || candidate == self.track_id {
                        continue;
                    }
                    let route_gain = unsafe {
                        crate::routing_engine_core::hirari_routing_engine_connection_gain(
                            self.state.routing,
                            candidate,
                            destination,
                        )
                    };
                    if route_gain.is_finite() && route_gain > 0.0 {
                        outbound.entry(candidate).or_default().push(FreezeRoutedEdge {
                            destination,
                            gain: route_gain,
                            send_pre_fader: None,
                        });
                        if !inbound.contains(&candidate) {
                            inbound.push(candidate);
                        }
                    }
                    let send_gain = unsafe {
                        crate::routing_engine_core::hirari_routing_engine_send_gain(
                            self.state.routing,
                            candidate,
                            destination,
                        )
                    };
                    if send_gain.is_finite() && send_gain > 0.0 {
                        let pre_fader = unsafe {
                            crate::routing_engine_core::hirari_routing_engine_send_pre_fader(
                                self.state.routing,
                                candidate,
                                destination,
                            )
                        };
                        outbound.entry(candidate).or_default().push(FreezeRoutedEdge {
                            destination,
                            gain: send_gain,
                            send_pre_fader: Some(pre_fader),
                        });
                        if !inbound.contains(&candidate) {
                            inbound.push(candidate);
                        }
                    }
                }
            }
            inbound.sort_unstable();
            inbound.dedup();
            for &node in &inbound {
                if visited.insert(node) {
                    discovery.push(node);
                    queue.push_back((node, true));
                }
            }
            combined.insert(destination, inbound);
        }
        let participant_set: HashSet<u32> = discovery.iter().copied().collect();
        let mut filtered: HashMap<u32, Vec<u32>> = HashMap::new();
        for node in &discovery {
            let deps = combined
                .get(node)
                .map_or_else(Vec::new, |inbound| {
                    inbound
                        .iter()
                        .copied()
                        .filter(|dep| participant_set.contains(dep))
                        .collect()
                });
            filtered.insert(*node, deps);
        }
        self.participants = dependency_order(&discovery, &filtered, &[]);
        self.sidechain_sources = self
            .participants
            .iter()
            .copied()
            .filter(|id| detector_sources.contains(id))
            .collect();
        for edges in outbound.values_mut() {
            edges.sort_by_key(|edge| {
                (
                    edge.destination,
                    edge.send_pre_fader.map_or(0, |pre| if pre { 1 } else { 2 }),
                )
            });
        }
        self.outbound = outbound;
        self.seed_freeze_send_pdc_kernels();
    }

    /// The source track's manual delay at render position 0 (0 when the
    /// source cannot be opened; it then renders nothing anyway). The
    /// runtime atomic alone would be the value at the current live
    /// playhead, so the delay lane is evaluated at 0 instead (see
    /// `manual_delay_at_render_start`); automation may still move the
    /// delay during the render — the fanout passes the post-process
    /// value per sub-chunk, so only the settled seed total uses this read.
    fn source_track_delay_at_render_start(&self, source: u32) -> u32 {
        let Some(session) = crate::track_session::TrackSession::open(self.host, source) else {
            return 0;
        };
        let Some(runtime) = track_runtime::runtime(session.runtime()) else {
            return 0;
        };
        manual_delay_at_render_start(runtime.delay_samples(), session.automation())
    }

    /// Seeds one freeze-local send-PDC kernel per outbound send link that
    /// has a live kernel slot, settled at the render-start total delay
    /// (`requested` PDC + the source's manual track delay evaluated at
    /// render position 0). Links without a live slot get no kernel: the
    /// live fanout sums their taps uncompensated (manual delay
    /// included), and the freeze fanout keeps that fallback byte-for-byte.
    ///
    /// Seeding settles instead of cloning ring contents, deliberately: the
    /// live rings hold audio from whatever the transport played before the
    /// freeze pin, at timeline positions unrelated to the capture window.
    /// Cloning them would replay that stale audio into the snapshot's first
    /// `delay` samples — the stale-tap class this render exists to avoid —
    /// and tie the capture to pre-freeze playback history. Zero-history
    /// settled kernels match the freeze-from-playhead-zero reset every
    /// participant already gets, which is also why the manual-delay half
    /// of the seed is the lane value at position 0 rather than the atomic
    /// at build time: the first sub-chunk's fanout passes exactly that
    /// position-0 value, so the kernel starts settled instead of running
    /// a spurious crossfade from wherever the live playhead had moved
    /// the delay. The one behavioural approximation: a live kernel caught
    /// mid-64-sample-transition at pin time is seeded settled at the
    /// render-start total, skipping the remainder of that crossfade
    /// (bounded to the ≤64 samples of that link); delay changes during
    /// the render still transition in the freeze-local kernel exactly as
    /// live.
    fn seed_freeze_send_pdc_kernels(&mut self) {
        let mut send_links: Vec<(u32, u32)> = Vec::new();
        for (source, edges) in &self.outbound {
            for edge in edges {
                if edge.send_pre_fader.is_some()
                    && !send_links.contains(&(*source, edge.destination))
                {
                    send_links.push((*source, edge.destination));
                }
            }
        }
        let mut kernels: std::collections::HashMap<(u32, u32), FreezeSendPdcKernel> =
            std::collections::HashMap::new();
        for (source, destination) in send_links {
            let Some(snapshot) =
                (unsafe { hirari_routing_engine_send_pdc_snapshot(self.state.routing, source, destination) })
            else {
                continue;
            };
            let handle = crate::routing_graph_pdc::hirari_send_pdc_create();
            if handle.is_null() {
                continue;
            }
            unsafe {
                crate::routing_graph_pdc::send_pdc_seed_settled(
                    handle,
                    snapshot.requested,
                    self.source_track_delay_at_render_start(source),
                )
            };
            kernels.insert((source, destination), FreezeSendPdcKernel { handle });
        }
        self.send_pdc_kernels = kernels;
    }

    pub(crate) fn track_end(&self) -> u64 {
        self.notes.track_end(self.track_id)
    }

    pub(crate) fn notes_are_current(&self) -> bool {
        self.notes.track_is_current(self.track_id)
    }

    /// The engine's sidechain gate handle, for arming a runtime whose
    /// insert chain reads detector taps (`copy_link` in the sandbox
    /// submit path). The live walk stamps it per block; the offline loop
    /// stamps it per chunk instead.
    pub(crate) fn sidechain_gate(&self) -> *mut c_void {
        self.state.sidechain
    }

    fn sidechain_generation(&self) -> u64 {
        self.state.generation.load(Ordering::Relaxed).max(1)
    }

    fn bpm_at(&self, playhead: u64) -> f64 {
        unsafe { crate::tempo::bpm_at_sample(self.state.tempo, playhead) }
    }

    fn reset_track_notes(&self, track: *mut c_void) {
        self.state.clear_midi(track);
        self.state.all_notes_off(track, 0);
    }

    pub(crate) fn reset_notes(&self) {
        self.reset_track_notes(self.track);
    }

    /// Restarts every staged participant's offline state (strip, chain,
    /// built-in instrument, hints, delay line), clears its staged MIDI and
    /// its bus stages, exactly as the target's reset does, so the render is
    /// deterministic from playhead zero and no offline tail leaks into
    /// live playback. Participants cover the detector sources and every
    /// routed contributor whose offline render mutated processor state.
    pub(crate) fn reset_sidechain_sources(&self) {
        for &participant_id in &self.participants {
            let Some(session) =
                crate::track_session::TrackSession::open(self.host, participant_id)
            else {
                continue;
            };
            unsafe {
                crate::track_runtime::hirari_track_runtime_reset_for_offline_render(
                    session.runtime(),
                )
            };
            self.reset_track_notes(session.track());
            let bus = self.state.bus_state(session.track());
            if !bus.is_null() {
                unsafe { crate::bus_audio::hirari_bus_audio_clear(bus, MAX_BUS_FRAMES as u32) };
            }
        }
    }

    pub(crate) fn stage(&self, runtime: *mut c_void, playhead: u64, frames: u32) {
        self.stage_track(self.track, runtime, self.track_id, playhead, frames);
    }

    fn stage_track(
        &self,
        track: *mut c_void,
        runtime: *mut c_void,
        track_id: u32,
        playhead: u64,
        frames: u32,
    ) {
        if playhead != 0 {
            self.state.clear_midi(track);
        }
        let bpm = self.bpm_at(playhead);
        unsafe { track_runtime::hirari_track_runtime_set_transport(runtime, bpm, 1) };
        let stage = MidiStage {
            state: self.state,
            view: View::default(), // Freeze supplies the track directly.
            sample_rate: self.sample_rate,
            playhead,
        };
        let end = playhead + u64::from(frames);
        self.notes.schedule(
            playhead..end,
            crate::midi_note_edit::MidiChase::None,
            1,
            |note, offset, off| {
                if note.track_id == track_id {
                    stage.track_note(track, note, offset, off);
                }
            },
        );
    }

    /// Renders the whole staged closure over `[playhead, playhead + frames)`
    /// and publishes every detector source's taps before the target's
    /// chain runs. A participant that cannot be resolved or prepared
    /// contributes silence — deterministic, and never the previous
    /// block's tap replayed as if it were this window's signal.
    ///
    /// Accumulation model (mirrors the live `walk_graph` + fanout, run as
    /// one bounded offline walk per freeze chunk):
    ///
    /// - Cadence: the chunk renders in sub-chunks of the smallest work
    ///   capacity among resolvable participants (also capped at the bus
    ///   stage cap when a bus participates), so every participant
    ///   processes the same timeline window in the same step, exactly as
    ///   one live block. Each participant renders exactly once per
    ///   sub-chunk, in dependency order (routed contributors and detector
    ///   sources before the nodes they feed; a cycle remainder keeps
    ///   discovery order and its back-edges contribute nothing that
    ///   sub-chunk, as a live fanout into an already-walked node is
    ///   cleared unread at the next block).
    /// - Per sub-chunk, every participant is staged first (its MIDI for
    ///   the window scheduled, its work buffer cleared, its bus stages
    ///   cleared), then walked in order: a bus reads its pre-FX stage
    ///   into its work buffer, `process_accumulated` runs its regions,
    ///   MIDI, inserts and finalize on top of whatever earlier fanout
    ///   accumulated (mute, deactivation and a frozen snapshot honoured
    ///   inside, solo gating not applied — the freeze capture model),
    ///   a detector source publishes this sub-chunk's taps at once (so a
    ///   consumer source later in the same sub-chunk reads this window,
    ///   not a stale tap), a bus replaces its post stage, and the node
    ///   fans out: a normal route contributes its post-fader work tap at
    ///   the route gain, a send contributes its pre- or post-fader send
    ///   tap (the send's snapshotted tap point) at the send gain — into
    ///   a bus destination's pre-FX stage, into a non-bus destination's
    ///   work buffer for routes, and nowhere for a send into a non-bus
    ///   destination (the live kernel drops those too). Non-finite
    ///   contribution samples sum as silence.
    /// - Routes fan out as a stateless gain/tap sum. Sends into a bus run
    ///   through freeze-local send-PDC kernels (`seed_freeze_send_pdc_kernels`):
    ///   real kernel instances seeded settled at build time from the live
    ///   links' requested PDC plus each source's manual delay evaluated at
    ///   render position 0, advanced only by this walk and discarded at
    ///   render end, so live delay histories stay byte-identical and no
    ///   freeze audio leaks into later live sends. Links without a live
    ///   kernel slot keep the direct uncompensated sum, mirroring the live
    ///   fanout fallback.
    ///   Feedback edges, plugin aux outputs and monitor input remain
    ///   outside this walk (declared exclusions — the live walk's
    ///   one-block-delayed and device-input paths have no offline
    ///   counterpart here).
    /// - At chunk end every detector source's accumulated taps are
    ///   re-published at chunk length, preserving the gate state the
    ///   pre-walk staging published.
    pub(crate) fn stage_sidechain_sources(&self, playhead: u64, frames: u32) {
        // The gate stores at most 4096 frames per publish; freeze chunks
        // are 1024 (`RENDER_BLOCK_FRAMES`), far below the cap. A larger
        // window publishes nothing, exactly as the per-source staging did.
        const MAX_PUBLISH_FRAMES: u32 = 4096;
        if frames == 0 || frames > MAX_PUBLISH_FRAMES || self.participants.is_empty() {
            return;
        }
        // One sub-chunk size for the whole walk: the smallest resolvable
        // participant work capacity, capped at the bus stage size when a
        // bus participates (its pre/post stages address at most that).
        let mut capacity = frames;
        let mut resolvable = false;
        for &participant_id in &self.participants {
            let Some(session) =
                crate::track_session::TrackSession::open(self.host, participant_id)
            else {
                continue;
            };
            let Some(runtime) = track_runtime::runtime(session.runtime()) else {
                continue;
            };
            let work_storage = runtime.work_storage();
            if work_storage.is_null() {
                continue;
            }
            let participant_capacity =
                unsafe { hirari_audio_buffer_storage_samples(work_storage) };
            if participant_capacity == 0 {
                continue;
            }
            resolvable = true;
            capacity = capacity.min(participant_capacity);
            if !self.state.bus_state(session.track()).is_null() {
                capacity = capacity.min(MAX_BUS_FRAMES as u32);
            }
        }
        let count = frames as usize;
        let mut taps: std::collections::HashMap<u32, ChunkTaps> = self
            .sidechain_sources
            .iter()
            .map(|&source_id| (source_id, ChunkTaps::new(count)))
            .collect();
        if !resolvable {
            for &source_id in &self.sidechain_sources {
                self.publish_silent_sidechain_source(source_id, frames);
            }
            return;
        }
        let mut offset = 0u32;
        while offset < frames {
            let sub = capacity.min(frames - offset).max(1);
            let sub_playhead = playhead + u64::from(offset);
            let at = offset as usize;
            let n = sub as usize;
            // Stage every participant before any fanout lands in its work
            // buffer: schedule this window's MIDI, clear the work buffer
            // and the bus stages, exactly as the live block head does.
            // Sessions never nest, so each participant is opened, staged
            // and dropped in turn.
            for &participant_id in &self.participants {
                let Some(session) =
                    crate::track_session::TrackSession::open(self.host, participant_id)
                else {
                    continue;
                };
                let Some(runtime) = track_runtime::runtime(session.runtime()) else {
                    continue;
                };
                runtime.set_sidechain_gate(self.state.sidechain);
                self.stage_track(
                    session.track(),
                    session.runtime(),
                    participant_id,
                    sub_playhead,
                    sub,
                );
                runtime.stage(sub, self.bpm_at(sub_playhead), true);
                let bus = self.state.bus_state(session.track());
                if !bus.is_null() {
                    unsafe { crate::bus_audio::hirari_bus_audio_clear(bus, sub) };
                }
            }
            // Walk in dependency order. A node's planes are copied out
            // before its session drops; the fanout then opens each
            // destination in turn and sums into it before its own step.
            let mut processed: std::collections::HashSet<u32> =
                std::collections::HashSet::new();
            for &participant_id in &self.participants {
                let is_source = taps.contains_key(&participant_id);
                let mut planes = NodePlanes::zero(n);
                let mut rendered = false;
                if let Some(session) =
                    crate::track_session::TrackSession::open(self.host, participant_id)
                {
                    if let Some(runtime) = track_runtime::runtime(session.runtime()) {
                        runtime.set_sidechain_gate(self.state.sidechain);
                        let bus = self.state.bus_state(session.track());
                        if !bus.is_null() {
                            if let Some(work) = runtime.work(sub) {
                                unsafe {
                                    hirari_bus_audio_read(bus, work.left, work.right, sub, false)
                                };
                            }
                        }
                        runtime.process_accumulated(sub, sub_playhead, false);
                        planes.source_delay_samples = runtime.delay_samples();
                        if !bus.is_null() {
                            if let Some(work) = runtime.work(sub) {
                                unsafe {
                                    hirari_bus_audio_replace_post(
                                        bus,
                                        work.left.cast_const(),
                                        work.right.cast_const(),
                                        sub,
                                    )
                                };
                            }
                        }
                        freeze_copy_tap(
                            runtime.work(sub),
                            &mut planes.work_left,
                            &mut planes.work_right,
                        );
                        freeze_copy_tap(
                            runtime.send_pre(sub),
                            &mut planes.send_pre_left,
                            &mut planes.send_pre_right,
                        );
                        freeze_copy_tap(
                            runtime.send_post(sub),
                            &mut planes.send_post_left,
                            &mut planes.send_post_right,
                        );
                        rendered = true;
                        if is_source {
                            if let Some(accumulated) = taps.get_mut(&participant_id) {
                                freeze_copy_tap(
                                    runtime.pre_insert(sub),
                                    &mut accumulated.pre_left[at..at + n],
                                    &mut accumulated.pre_right[at..at + n],
                                );
                                freeze_copy_tap(
                                    runtime.pre_fader(sub),
                                    &mut accumulated.post_left[at..at + n],
                                    &mut accumulated.post_right[at..at + n],
                                );
                                freeze_copy_tap(
                                    runtime.work(sub),
                                    &mut accumulated.fader_left[at..at + n],
                                    &mut accumulated.fader_right[at..at + n],
                                );
                                // Publish this sub-chunk now so a consumer
                                // source later in the walk reads this
                                // window's detector signal.
                                self.publish_sidechain_source(
                                    participant_id,
                                    sub,
                                    &accumulated.pre_left[at..at + n],
                                    &accumulated.pre_right[at..at + n],
                                    &accumulated.post_left[at..at + n],
                                    &accumulated.post_right[at..at + n],
                                    &accumulated.fader_left[at..at + n],
                                    &accumulated.fader_right[at..at + n],
                                );
                            }
                        }
                    }
                }
                if is_source && !rendered {
                    self.publish_silent_sidechain_source(participant_id, sub);
                }
                processed.insert(participant_id);
                if rendered {
                    self.fan_out_frozen_node(participant_id, &planes, sub, &processed);
                }
            }
            offset += sub;
        }
        for (&source_id, accumulated) in &taps {
            self.publish_sidechain_source(
                source_id,
                frames,
                &accumulated.pre_left,
                &accumulated.pre_right,
                &accumulated.post_left,
                &accumulated.post_right,
                &accumulated.fader_left,
                &accumulated.fader_right,
            );
        }
    }

    /// Sums one processed participant's routed/sent contributions into
    /// the participants that walk after it this sub-chunk. Destinations
    /// already walked (including the source itself and cycle back-edges)
    /// are skipped: in the live walk their fanout lands after their own
    /// step and is cleared unread at the next block.
    fn fan_out_frozen_node(
        &self,
        source_id: u32,
        planes: &NodePlanes,
        frames: u32,
        processed: &std::collections::HashSet<u32>,
    ) {
        let Some(edges) = self.outbound.get(&source_id) else {
            return;
        };
        for edge in edges {
            if processed.contains(&edge.destination)
                || !edge.gain.is_finite()
                || edge.gain <= 0.0
            {
                continue;
            }
            let (source_left, source_right) = match edge.send_pre_fader {
                None => (&planes.work_left, &planes.work_right),
                Some(true) => (&planes.send_pre_left, &planes.send_pre_right),
                Some(false) => (&planes.send_post_left, &planes.send_post_right),
            };
            let Some(session) =
                crate::track_session::TrackSession::open(self.host, edge.destination)
            else {
                continue;
            };
            let Some(runtime) = track_runtime::runtime(session.runtime()) else {
                continue;
            };
            let bus = self.state.bus_state(session.track());
            if !bus.is_null() {
                // Bus destinations accumulate into the pre-FX stage the
                // destination step reads over its work buffer — routes
                // and sends alike, as the live fanout does. Sends with a
                // freeze-local kernel first run through it (delayed tap
                // at unity gain, gain already applied inside the kernel,
                // exactly as the live fanout's scratch path); a kernel
                // that refuses the block falls back to the direct sum.
                let compensated = if edge.send_pre_fader.is_some() {
                    self.send_pdc_kernels
                        .get(&(source_id, edge.destination))
                        .and_then(|kernel| {
                            let count = frames as usize;
                            let mut delayed_left = vec![0.0; count];
                            let mut delayed_right = vec![0.0; count];
                            let processed = unsafe {
                                crate::routing_graph_pdc::hirari_send_pdc_process(
                                    kernel.handle,
                                    source_left.as_ptr(),
                                    source_right.as_ptr(),
                                    delayed_left.as_mut_ptr(),
                                    delayed_right.as_mut_ptr(),
                                    frames,
                                    planes.source_delay_samples,
                                    edge.gain,
                                )
                            };
                            processed.then(|| {
                                unsafe {
                                    hirari_bus_audio_accumulate(
                                        bus,
                                        delayed_left.as_ptr(),
                                        delayed_right.as_ptr(),
                                        frames,
                                        1.0,
                                    )
                                }
                            })
                        })
                        .is_some()
                } else {
                    false
                };
                if !compensated {
                    unsafe {
                        hirari_bus_audio_accumulate(
                            bus,
                            source_left.as_ptr(),
                            source_right.as_ptr(),
                            frames,
                            edge.gain,
                        )
                    };
                }
            } else if edge.send_pre_fader.is_none() {
                // A route into a non-bus destination sums into the work
                // buffer its step is about to render (regions add on
                // top, inserts/fader then apply). A send into a non-bus
                // destination is dropped, mirroring the live kernel.
                if let Some(work) = runtime.work(frames) {
                    let count = frames as usize;
                    let dest_left =
                        unsafe { slice::from_raw_parts_mut(work.left, count) };
                    let dest_right =
                        unsafe { slice::from_raw_parts_mut(work.right, count) };
                    freeze_sum_into(dest_left, dest_right, source_left, source_right, edge.gain);
                }
            }
        }
    }

    fn publish_sidechain_source(
        &self,
        source_id: u32,
        frames: u32,
        pre_left: &[f32],
        pre_right: &[f32],
        post_left: &[f32],
        post_right: &[f32],
        fader_left: &[f32],
        fader_right: &[f32],
    ) {
        unsafe {
            hirari_sidechain_engine_publish_source(
                self.state.sidechain,
                source_id,
                pre_left.as_ptr(),
                pre_right.as_ptr(),
                post_left.as_ptr(),
                post_right.as_ptr(),
                fader_left.as_ptr(),
                fader_right.as_ptr(),
                frames,
                self.sample_rate as u32,
                self.sidechain_generation(),
            )
        };
    }
}
