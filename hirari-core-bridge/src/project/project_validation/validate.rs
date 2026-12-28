

impl ProjectDocument {


    pub fn validate(&self) -> Result<()> {

        if self.schema_version != PROJECT_SCHEMA_VERSION {
            bail!("unsupported project schema version {}", self.schema_version);
        }
        if self.metadata.version != PROJECT_SCHEMA_VERSION {
            bail!("metadata version does not match project schema");
        }
        if self.contract_version != PROJECT_CONTRACT_VERSION {
            bail!(
                "unsupported project contract version {}",
                self.contract_version
            );
        }
        if Uuid::parse_str(&self.project_id).is_err() {
            bail!("project id must be a UUID");
        }
        if self.metadata.name.trim().is_empty() {
            bail!("project name must not be empty");
        }
        if !self.metadata.bpm.is_finite() || !(20.0..=300.0).contains(&self.metadata.bpm) {
            bail!("project BPM is outside the supported range");
        }
        if !(0..=11).contains(&self.metadata.key_root) {
            bail!("project key root is outside the supported range");
        }
        if crate::tonal_sync::ScaleTypeRust::from_index(self.metadata.scale_type).is_none() {
            bail!("project scale type is unsupported");
        }
        // The engine and every DSP module reject a rate below 8 kHz. Hydration
        // would otherwise save cleanly, fail to apply the config, and then roll
        // the whole project back at the sample-rate identity check.
        if self.sample_rate.fract() != 0.0
            || !crate::dsp_limits::is_supported_sample_rate(self.sample_rate)
        {
            bail!("project sample rate is invalid");
        }
        if !self.master_gain.is_finite() || !(0.0..=2.0).contains(&self.master_gain) {
            bail!("project master gain is invalid");
        }
        if let Some(control_room) = &self.control_room {
            if !control_room.validate() {
                bail!("project control room state is invalid");
            }
        }
        // Hydration restores an ordered range even when looping is off, so the
        // user's last selection survives reopening. Only the canonical empty
        // disabled state may have equal bounds.
        if self.cycle_start_sample >= self.cycle_end_sample
            && (self.cycle_enabled || self.cycle_start_sample != 0 || self.cycle_end_sample != 0)
        {
            bail!("project cycle range is invalid");
        }
        // Punch points are independent locators: either point may be unset
        // (a draft locator while punch is off), but a set pair must be
        // ordered and non-empty — the recording session's punch window
        // rejects an empty or inverted pair — and an enabled punch needs
        // both points.
        if let (Some(punch_start), Some(punch_end)) =
            (self.punch_start_sample, self.punch_end_sample)
        {
            if punch_end <= punch_start {
                bail!("project punch range is invalid");
            }
        }
        if self.punch_enabled
            && (self.punch_start_sample.is_none() || self.punch_end_sample.is_none())
        {
            bail!("project punch range is invalid");
        }
        for vocal in &self.openutau_vocals {
            crate::openutau::validate_source(&vocal.source_path)
                .map_err(|error| anyhow::anyhow!(error))?;
            crate::openutau::validate_render(&vocal.rendered_audio_path)
                .map_err(|error| anyhow::anyhow!(error))?;
            let tuning = [
                vocal.tuning.scoop,
                vocal.tuning.vibrato,
                vocal.tuning.dynamics,
                vocal.tuning.consonants,
            ];
            if tuning
                .iter()
                .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
            {
                bail!("OpenUtau vocal tuning values are invalid");
            }
        }
        if self.metadata.tracks_count as usize != self.tracks.len() {
            bail!("metadata track count does not match track data");
        }
        if self.tracks.len() > MAX_PROJECT_TRACKS {
            bail!("project contains too many tracks");
        }
        if self.regions.len() > MAX_PROJECT_REGIONS {
            bail!("project contains too many regions");
        }
        // The step-sequencer store restores at most 1,024 patterns and rejects
        // the whole snapshot past that, so the save gate must be at least as
        // strict or the file will not open again.
        if self.step_sequencer_patterns.len() > 1_024 {
            bail!("project contains too many step-sequencer patterns");
        }
        if self.plugin_instances.len() > MAX_PROJECT_PLUGIN_INSTANCES {
            bail!("project contains too many plugin instances");
        }
        if self.comp_takes.len() > MAX_PROJECT_COMP_TAKES {
            bail!("project contains too many comp takes");
        }
        if self.comp_segments.len() > MAX_PROJECT_COMP_SEGMENTS {
            bail!("project contains too many comp segments");
        }
        if self.freeze_artifacts.len() > MAX_PROJECT_TRACKS {
            bail!("project contains too many freeze artifacts");
        }
        if self.sidechain_routes.len() > crate::sidechain_manager::SIDECHAIN_SLOTS {
            bail!("project contains too many sidechain routes");
        }
        if self.feedback_routes.len() > 16 {
            bail!("project contains too many feedback routes");
        }
        let track_ids: HashSet<u32> = self.tracks.iter().map(|track| track.id).collect();
        // Several persisted tables are rebuilt by hydration in document
        // track order (layout routes are written per track, freeze
        // artifacts are collected per track). Their canonical order is
        // defined by this map, so it is built once up front.
        let track_document_order = self
            .tracks
            .iter()
            .enumerate()
            .map(|(index, track)| (track.id, index))
            .collect::<std::collections::HashMap<u32, usize>>();
        let bus_track_ids: HashSet<u32> = self
            .tracks
            .iter()
            .filter(|track| matches!(track.track_type.as_str(), "Bus" | "Aux"))
            .map(|track| track.id)
            .collect();
        // `ControlRoomRuntimeSnapshot::from_state` resolves every Cue bus to
        // a native Bus/Aux id and aborts the whole load when the persisted id
        // names a normal track. Admission has to know the track topology.
        if let Some(control_room) = &self.control_room {
            for cue in &control_room.cues {
                if cue
                    .bus_track_id
                    .is_some_and(|bus_id| !bus_track_ids.contains(&bus_id))
                {
                    bail!("Control Room Cue {} bus references a non-bus track", cue.id);
                }
            }
        }
        validate_audio_input_assignments(&self.audio_input_assignments, &track_ids)?;
        if self.audio_routes.len() > MAX_PROJECT_TRACKS {
            bail!("project contains too many audio routes");
        }
        let mut audio_route_keys = HashSet::with_capacity(self.audio_routes.len());
        for route in &self.audio_routes {
            // Bus-indexed (multi-output aux) rows name a sandbox slot
            // on the source track: hydration re-registers the live
            // binding registry from them and never applies them
            // through the kernel, so the slot must exist as a sandbox
            // chain entry or the binding could never be restored.
            // Save emits these rows with send/pre_fader both off (the
            // tap is neither a kernel route nor a fader send); any
            // other flag shape would not survive the next save's
            // registry merge, so it is not representable either.
            let aux_slot_is_sandbox = route.source_bus_index == 0
                || track_document_order
                    .get(&route.source_id)
                    .and_then(|position| self.tracks.get(*position))
                    .and_then(|track| track.plugin_types.get(route.source_plugin_index as usize))
                    .is_some_and(|kind| *kind == u32::MAX);
            if route.source_id == route.destination_id
                || !track_ids.contains(&route.source_id)
                || !track_ids.contains(&route.destination_id)
                || !route.gain.is_finite()
                // Hydration restores every persisted route with `enabled=true`,
                // and the routing engine has no zero-gain edge: disabling a
                // route removes it entirely. A zero gain would save cleanly
                // and then fail the whole load, so it is not representable.
                || route.gain <= 0.0
                || route.gain > 2.0
                || (route.send && !bus_track_ids.contains(&route.destination_id))
                || (!route.send && route.pre_fader)
                // Bus range + plug-in-index-without-bus rule (the
                // staged-plane bound and the slot field's meaning).
                || route.validate().is_err()
                || !aux_slot_is_sandbox
                || (route.source_bus_index > 0 && (route.send || route.pre_fader))
                // A main-pair kernel edge and a bus-indexed aux edge
                // between the same pair are distinct connections
                // (the registry keys bindings by slot+bus), so the
                // dedup key carries the bus fields.
                || !audio_route_keys.insert((
                    route.source_id,
                    route.destination_id,
                    route.send,
                    route.source_bus_index,
                    route.source_plugin_index,
                ))
            {
                bail!("invalid or duplicate audio route");
            }
        }
        let mut sidechain_keys = HashSet::with_capacity(self.sidechain_routes.len());
        for route in &self.sidechain_routes {
            if route.source_id == 0
                || route.destination_id == 0
                || route.source_id == route.destination_id
                || !track_ids.contains(&route.source_id)
                || !track_ids.contains(&route.destination_id)
                // The sidechain runtime reserves index 65_535 as its empty
                // slot key, so it is not a representable plugin index.
                || route.plugin_index >= 65_535
                || route.tap_point > 2
                || !sidechain_keys.insert((route.destination_id, route.plugin_index))
            {
                bail!("invalid or duplicate sidechain route");
            }
        }
        // The layout writer emits sidechain routes grouped by destination
        // track in document order, and `from_layout_json` collects them in
        // that order. An interleaved table would be applied to the native
        // store in file order and then written back regrouped, so require
        // the canonical grouping at admission time.
        let mut previous_sidechain_destination = None;
        for route in &self.sidechain_routes {
            let position = track_document_order[&route.destination_id];
            if previous_sidechain_destination.is_some_and(|previous| position < previous) {
                bail!("sidechain routes are not in canonical destination-track order");
            }
            previous_sidechain_destination = Some(position);
        }
        let mut feedback_keys = HashSet::with_capacity(self.feedback_routes.len());
        for route in &self.feedback_routes {
            if route.source_id == 0
                || route.destination_id == 0
                || route.source_id == route.destination_id
                || !track_ids.contains(&route.source_id)
                || !track_ids.contains(&route.destination_id)
                || !route.gain.is_finite()
                || !(0.0..=2.0).contains(&route.gain)
                || !feedback_keys.insert((route.source_id, route.destination_id))
            {
                bail!("invalid or duplicate feedback route");
            }
        }
        // Feedback routes are written per source track, mirroring the
        // sidechain grouping above: an interleaved table would come back
        // regrouped by source track on the next save.
        let mut previous_feedback_source = None;
        for route in &self.feedback_routes {
            let position = track_document_order[&route.source_id];
            if previous_feedback_source.is_some_and(|previous| position < previous) {
                bail!("feedback routes are not in canonical source-track order");
            }
            previous_feedback_source = Some(position);
        }
        // Audio connections and sidechain dependencies share one native PDC
        // graph. A cycle that only appears when both lists are combined would
        // save cleanly and then be rejected while hydrating the routes.
        let route_edges = self
            .audio_routes
            .iter()
            .map(|route| (route.source_id, route.destination_id))
            .chain(
                self.sidechain_routes
                    .iter()
                    .map(|route| (route.source_id, route.destination_id)),
            );
        if routing_graph_has_cycle(route_edges) {
            bail!("project routing graph contains a cycle");
        }
        let mut freeze_track_ids = HashSet::with_capacity(self.freeze_artifacts.len());
        let mut total_freeze_bytes = 0u64;
        for artifact in &self.freeze_artifacts {
            if artifact.track_id == 0
                || !track_ids.contains(&artifact.track_id)
                || !freeze_track_ids.insert(artifact.track_id)
                || artifact.project_generation == 0
                || artifact.audio_generation == 0
                || artifact.total_samples == 0
                || artifact.total_samples > MAX_FREEZE_SAMPLES
                || artifact.sample_rate == 0
                // Hydration restores the cache at the project's sample rate,
                // and the WAV decoder rejects a file that differs by more than
                // half a hertz. A mismatched artifact would save and then
                // abort the whole load.
                || (f64::from(artifact.sample_rate) - self.sample_rate).abs() > 0.5
                || artifact.path.trim().is_empty()
                || artifact.path.len() > 4096
                || artifact.path.contains('\0')
                || artifact.content_checksum == 0
            {
                bail!(
                    "invalid freeze artifact metadata for track {}",
                    artifact.track_id
                );
            }
            total_freeze_bytes = total_freeze_bytes
                .checked_add(artifact.total_samples.saturating_mul(8))
                .ok_or_else(|| anyhow::anyhow!("freeze artifact size overflows"))?;
            if total_freeze_bytes > MAX_FREEZE_CACHE_BYTES {
                bail!("freeze cache budget exceeded");
            }
        }
        // Freeze artifacts are derived from the native layout one per
        // frozen track, in document track order. A table in any other
        // order would be rewritten by the next save's derivation.
        let mut previous_freeze_position = None;
        for artifact in &self.freeze_artifacts {
            let position = track_document_order[&artifact.track_id];
            if previous_freeze_position.is_some_and(|previous| position <= previous) {
                bail!("freeze artifacts are not in canonical track order");
            }
            previous_freeze_position = Some(position);
        }
        let mut comp_take_ids = HashSet::with_capacity(self.comp_takes.len());
        let mut comp_take_bounds = std::collections::HashMap::with_capacity(self.comp_takes.len());
        let mut comp_take_names = HashSet::with_capacity(self.comp_takes.len());
        for take in &self.comp_takes {
            take.validate()?;
            if !comp_take_ids.insert(take.id) {
                bail!("duplicate comp take id {}", take.id);
            }
            // `CompingOrchestrator::add_take` trims the name and compares it
            // case-insensitively, refusing a duplicate without telling the
            // caller. The loader ignores that refusal, so a document with two
            // such takes would open with the second one silently missing.
            if !comp_take_names.insert(take.name.trim().to_ascii_lowercase()) {
                bail!("duplicate comp take name {:?}", take.name);
            }
            comp_take_bounds.insert(take.id, (take.start_sample, take.end_sample));
        }
        // `CompingOrchestrator::set_segments` sorts the table by start on
        // hydration, so a document with a different order would come back
        // rewritten. Require the canonical order at admission time.
        let mut previous_comp_start = None;
        for segment in &self.comp_segments {
            segment.validate()?;
            if previous_comp_start.is_some_and(|previous| segment.start_sample < previous) {
                bail!("comp segments are not in document order");
            }
            let Some(&(take_start, take_end)) = comp_take_bounds.get(&segment.take_id) else {
                bail!("comp segment references unknown take {}", segment.take_id);
            };
            // `set_segments` silently refuses a segment that is not wholly
            // inside its take, and the loader ignores that refusal before its
            // audit passes on the empty result. Refuse such a document here so
            // a saved comp cannot disappear on the next open.
            if segment.start_sample < take_start
                || segment.start_sample.saturating_add(segment.length_samples) > take_end
            {
                bail!("comp segment falls outside take {}", segment.take_id);
            }
            previous_comp_start = Some(segment.start_sample);
        }
        let mut sorted_segments = self.comp_segments.clone();
        sorted_segments.sort_by_key(|segment| segment.start_sample);
        if sorted_segments.windows(2).any(|pair| {
            pair[0]
                .start_sample
                .checked_add(pair[0].length_samples)
                .is_none_or(|end| end > pair[1].start_sample)
        }) {
            bail!("comp segments overlap");
        }

        let mut total_state_bytes = 0usize;
        let mut total_string_bytes = self.metadata.name.len() + self.project_id.len();
        for track in &self.tracks {
            total_string_bytes = total_string_bytes
                .checked_add(track.name.len())
                .and_then(|value| {
                    track
                        .sandbox_plugin_paths
                        .iter()
                        .try_fold(value, |sum, path| sum.checked_add(path.len()))
                })
                .ok_or_else(|| anyhow::anyhow!("project string data size overflow"))?;
            for state in track
                .plugin_states
                .iter()
                .chain(track.sandbox_plugin_states.iter())
            {
                total_state_bytes = total_state_bytes
                    .checked_add(state.len())
                    .ok_or_else(|| anyhow::anyhow!("project plugin state size overflow"))?;
            }
        }
        for region in &self.regions {
            total_string_bytes = total_string_bytes
                .checked_add(region.name.len())
                .and_then(|value| value.checked_add(region.path.len()))
                .ok_or_else(|| anyhow::anyhow!("project string data size overflow"))?;
        }
        for plugin in &self.plugin_instances {
            total_string_bytes = total_string_bytes
                .checked_add(plugin.instance_id.len())
                .and_then(|value| value.checked_add(plugin.bundle_path.len()))
                .and_then(|value| value.checked_add(plugin.plugin_id.len()))
                .and_then(|value| value.checked_add(plugin.binary_hash.len()))
                .and_then(|value| value.checked_add(plugin.capability.len()))
                .and_then(|value| value.checked_add(plugin.plugin_version.len()))
                .and_then(|value| value.checked_add(plugin.architecture.len()))
                .and_then(|value| {
                    plugin
                        .component_ids
                        .iter()
                        .try_fold(value, |total, component| total.checked_add(component.len()))
                })
                .ok_or_else(|| anyhow::anyhow!("project string data size overflow"))?;
            total_state_bytes = total_state_bytes
                .checked_add(plugin.state_blob.len())
                .and_then(|value| value.checked_add(plugin.gui_state.len()))
                .ok_or_else(|| anyhow::anyhow!("project plugin state size overflow"))?;
            if plugin.parameter_ids.len() > MAX_PLUGIN_PARAMETERS {
                bail!("plugin parameter metadata is too large");
            }
            if plugin.parameter_values.len() > MAX_PLUGIN_PARAMETERS
                || plugin
                    .parameter_values
                    .iter()
                    .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
            {
                bail!("plugin parameter values are invalid");
            }
        }
        if total_state_bytes > MAX_PROJECT_STATE_BYTES {
            bail!("project plugin state data exceeds aggregate limit");
        }
        if total_string_bytes > MAX_PROJECT_STRING_BYTES {
            bail!("project string data exceeds aggregate limit");
        }
        if self.midi_events.len() > MAX_PROJECT_REGIONS {
            bail!("project MIDI event count exceeds aggregate limit");
        }
        if self.midi_events.iter().any(|event| !event.validate()) {
            bail!("project contains invalid MIDI, SysEx, or MIDI 2.0 event");
        }
        let midi_payload_bytes = self
            .midi_events
            .iter()
            .try_fold(0usize, |total, event| {
                let payload = match &event.kind {
                    MIDIEventKind::SysEx { data } => data.len(),
                    _ => 0,
                };
                total.checked_add(payload)
            })
            .ok_or_else(|| anyhow::anyhow!("project MIDI payload size overflow"))?;
        if midi_payload_bytes > MAX_PROJECT_MIDI_BYTES {
            bail!("project MIDI payload exceeds aggregate limit");
        }

        let mut track_ids = HashSet::with_capacity(self.tracks.len());
        for track in &self.tracks {
            if track.id == 0 {
                bail!("track id must be non-zero");
            }
            if !track_ids.insert(track.id) {
                bail!("duplicate track id {}", track.id);
            }
            if track.expression_map.len() > 255 {
                bail!(
                    "track {} expression map exceeds 255 articulation IDs",
                    track.id
                );
            }
            if track
                .expression_map_pro
                .as_ref()
                .is_some_and(|map| !map.validate())
            {
                bail!("track {} contains an invalid rich expression map", track.id);
            }
            let mut articulation_ids = HashSet::with_capacity(track.expression_map.len());
            let mut articulation_names = HashSet::with_capacity(track.expression_map.len());
            for mapping in &track.expression_map {
                let normalized_name = mapping.name.trim().to_ascii_lowercase();
                if mapping.articulation_id == 0
                    || mapping.name.len() > 128
                    || mapping.name.contains('\0')
                    || (!normalized_name.is_empty() && !articulation_names.insert(normalized_name))
                    || mapping.keyswitch_pitch.is_some_and(|pitch| pitch > 127)
                    || mapping.channel > 15
                    || mapping.outputs.len() + mapping.off_outputs.len() > 16
                    || mapping
                        .outputs
                        .iter()
                        .chain(&mapping.off_outputs)
                        .any(|output| !output.validate())
                    || !articulation_ids.insert(mapping.articulation_id)
                {
                    bail!(
                        "track {} contains an invalid or duplicate expression map entry",
                        track.id
                    );
                }
            }
            if track.plugin_types.iter().any(|plugin_type| {
                *plugin_type != u32::MAX
                    && *plugin_type > crate::internal_plugin_catalog::MAX_INTERNAL_PLUGIN_TYPE
            }) {
                bail!("track {} contains an unsupported plugin type", track.id);
            }
            if track.plugin_types.len() != track.plugin_states.len() {
                bail!("track {} plugin type/state counts differ", track.id);
            }
            if track.plugin_bypasses.len() != track.plugin_types.len() {
                bail!("track {} plugin bypass/type counts differ", track.id);
            }
            if track.plugin_parameter_values.len() != track.plugin_types.len() {
                bail!("track {} plugin parameter/type counts differ", track.id);
            }
            if track.plugin_gui_states.len() != track.plugin_types.len() {
                bail!("track {} plugin GUI state/type counts differ", track.id);
            }
            if track
                .plugin_gui_states
                .iter()
                .any(|state| state.len() > 1024 * 1024)
            {
                bail!("track {} contains oversized plugin GUI state", track.id);
            }
            if track
                .plugin_parameter_values
                .iter()
                .any(|values| values.len() > MAX_PLUGIN_PARAMETERS)
            {
                bail!(
                    "track {} contains too many plugin parameter values",
                    track.id
                );
            }
            if track
                .plugin_parameter_values
                .iter()
                .flatten()
                .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
            {
                bail!(
                    "track {} contains invalid plugin parameter values",
                    track.id
                );
            }
            if track.plugin_state_versions.len() != track.plugin_states.len() {
                bail!("track {} plugin state version counts differ", track.id);
            }
            if track
                .plugin_state_versions
                .iter()
                .any(|version| *version != PLUGIN_STATE_SCHEMA_VERSION)
            {
                bail!(
                    "track {} contains an unsupported plugin state version",
                    track.id
                );
            }
            if track
                .plugin_states
                .iter()
                .any(|state| state.len() > 4 * 1024 * 1024)
            {
                bail!("track {} contains oversized plugin state", track.id);
            }
            if track.sandbox_plugin_paths.len() != track.sandbox_plugin_states.len() {
                bail!("track {} sandbox path/state counts differ", track.id);
            }
            if track.sandbox_plugin_state_versions.len() != track.sandbox_plugin_states.len() {
                bail!(
                    "track {} sandbox plugin state version counts differ",
                    track.id
                );
            }
            if track
                .sandbox_plugin_state_versions
                .iter()
                .any(|version| *version != PLUGIN_STATE_SCHEMA_VERSION)
            {
                bail!(
                    "track {} contains an unsupported sandbox plugin state version",
                    track.id
                );
            }
            let sandbox_slots = track
                .plugin_types
                .iter()
                .filter(|plugin_type| **plugin_type == u32::MAX)
                .count();
            if sandbox_slots != track.sandbox_plugin_paths.len() {
                bail!(
                    "track {} sandbox plugin metadata does not match plugin types",
                    track.id
                );
            }
            if track
                .sandbox_plugin_states
                .iter()
                .any(|state| state.len() > 4 * 1024 * 1024)
            {
                bail!("track {} contains oversized sandbox plugin state", track.id);
            }
            if track
                .sandbox_plugin_paths
                .iter()
                .any(|path| !crate::plugin_sandbox_host::path_supported(path))
            {
                bail!("track {} contains an invalid sandbox plugin path", track.id);
            }
            // The name store is the only writer a live track name has, and it
            // refuses anything over `MAX_TRACK_NAME_BYTES`. A document carrying
            // a longer name would save cleanly and then load with an empty
            // name, because `EngineTrack::bind` hands the name to a store that
            // rejects it. Admission applies the store's own limit instead, so
            // the refusal happens while the caller can still see the error.
            if track.name.trim().is_empty() || track.name.contains('\0') {
                bail!("track {} name is empty or contains a NUL byte", track.id);
            }
            if track.name.len() > crate::track_name_store::MAX_TRACK_NAME_BYTES {
                bail!(
                    "track {} name is longer than the {} byte limit",
                    track.id,
                    crate::track_name_store::MAX_TRACK_NAME_BYTES
                );
            }
            if !track.volume.is_finite()
                || !(0.0..=2.0).contains(&track.volume)
                || !track.pan.is_finite()
                || !(-1.0..=1.0).contains(&track.pan)
                || track.track_delay_samples > 8192
            {
                bail!("track {} contains invalid data", track.id);
            }
            // `hirari_track_set_spatial` sanitizes non-finite values to zero
            // and clamps the rest to -100..=100. Reject instead, so a saved
            // position cannot come back silently moved.
            if !track.spatial_x.is_finite()
                || !track.spatial_y.is_finite()
                || !track.spatial_z.is_finite()
                || !(-100.0..=100.0).contains(&track.spatial_x)
                || !(-100.0..=100.0).contains(&track.spatial_y)
                || !(-100.0..=100.0).contains(&track.spatial_z)
            {
                bail!("track {} contains an invalid spatial position", track.id);
            }
            if track.midi_transpose.is_some_and(|value| {
                !value.is_finite()
                    || !(-crate::track_runtime::MIDI_MODIFIER_MAX_TRANSPOSE
                        ..=crate::track_runtime::MIDI_MODIFIER_MAX_TRANSPOSE)
                        .contains(&value)
            }) || track.midi_velocity_shift.is_some_and(|value| {
                !value.is_finite()
                    || !(-crate::track_runtime::MIDI_MODIFIER_MAX_VELOCITY_SHIFT
                        ..=crate::track_runtime::MIDI_MODIFIER_MAX_VELOCITY_SHIFT)
                        .contains(&value)
            }) || track.midi_velocity_scale.is_some_and(|value| {
                !value.is_finite()
                    || !(crate::track_runtime::MIDI_MODIFIER_MIN_SCALE
                        ..=crate::track_runtime::MIDI_MODIFIER_MAX_SCALE)
                        .contains(&value)
            }) || track.midi_velocity_compression.is_some_and(|value| {
                !value.is_finite()
                    || !(crate::track_runtime::MIDI_MODIFIER_MIN_COMPRESSION
                        ..=crate::track_runtime::MIDI_MODIFIER_MAX_COMPRESSION)
                        .contains(&value)
            }) || track.midi_velocity_limit.is_some_and(|value| {
                !value.is_finite()
                    || !(crate::track_runtime::MIDI_MODIFIER_MIN_LIMIT
                        ..=crate::track_runtime::MIDI_MODIFIER_MAX_LIMIT)
                        .contains(&value)
            }) {
                bail!("track {} contains invalid MIDI modifiers", track.id);
            }
            // Packed `0x00RRGGBB` colors only: the setter and the mirror
            // restore refuse anything above the bound, so admission must
            // too or the document would save and then fail to reload.
            // (`hidden` is a plain bool; every value is representable.)
            if track
                .color
                .is_some_and(|color| color > crate::project_contracts::MAX_TRACK_COLOR)
            {
                bail!("track {} contains an invalid color", track.id);
            }
            // Same fail-closed bound at admission: the setter and the
            // mirror restore refuse modes above Off, so a document
            // carrying one must not save and then fail to reload.
            if track.input_monitor_mode > crate::project_contracts::INPUT_MONITOR_MODE_OFF {
                bail!("track {} contains an invalid input monitor mode", track.id);
            }
            // `deactivated` is a plain bool; every value is
            // representable, so (like `hidden` above) admission needs
            // no bound for it.
            Self::native_track_type_code(&track.track_type)?;
        }

        if self.track_stacks.len() > MAX_TRACK_STACKS {
            bail!("project contains too many track stacks");
        }
        // Hydration recreates native tracks in document order, then sorts each
        // stack's member IDs numerically. A persisted list that does not follow
        // this order would be rewritten on the next save.
        let mut stack_ids = HashSet::with_capacity(self.track_stacks.len());
        let mut stack_member_track_ids = HashSet::new();
        for stack in &self.track_stacks {
            if stack.id == 0 || !stack_ids.insert(stack.id) || stack.name.trim().is_empty()
                || stack.name.len() > 256 || !stack.master_gain.is_finite()
                || !(0.0..=2.0).contains(&stack.master_gain)
                // The hydration path rejects a stack with no members; without
                // this check the document saves and then fails to load.
                || stack.member_track_ids.is_empty()
                || stack.member_track_ids.len() > 65_536
            {
                bail!("track stack metadata is invalid");
            }
            let mut members = HashSet::with_capacity(stack.member_track_ids.len());
            if stack.member_track_ids.iter().any(|track_id| {
                *track_id == 0 || !track_ids.contains(track_id) || !members.insert(*track_id)
            }) {
                bail!(
                    "track stack {} contains invalid or duplicate members",
                    stack.id
                );
            }
            if stack
                .member_track_ids
                .windows(2)
                .any(|pair| track_document_order[&pair[0]] >= track_document_order[&pair[1]])
            {
                bail!(
                    "track stack {} members are not in canonical document order",
                    stack.id
                );
            }
            // A track may belong to more than one Stack. Only duplicates
            // within this Stack are invalid; the outer set records the union
            // of members for baseline validation.
            stack_member_track_ids.extend(members);
        }
        if self.track_stack_base_volumes.len() > MAX_PROJECT_TRACKS {
            bail!("project contains too many Track Stack base volumes");
        }
        let mut base_volume_track_ids = HashSet::with_capacity(self.track_stack_base_volumes.len());
        // Canonical saves emit baselines in native track order, which is the
        // document track order after hydration.
        let mut previous_base_position = None;
    include!("project_validation_track_stacks.rs")
    }
}
