/// Shared admission rules for persisted documents and live Core mirrors.
/// Keeping this in one place prevents a runtime setter from accepting a route
/// that the next save would reject (or silently pruning it during hydration).
pub(crate) const MAX_TRACK_STACKS: usize = 65_536;

fn packed_automation_points(points: &[AutomationPointContract]) -> usize {
    let triples = points
        .iter()
        .map(|point| (point.time, f64::from(point.value), point.curve))
        .collect::<Vec<_>>();
    crate::automation::curve_eval::pack_lane_triples(&triples).len() / 3
}

fn routing_graph_has_cycle(edges: impl IntoIterator<Item = (u32, u32)>) -> bool {
    let mut adjacency: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();
    for (source, destination) in edges {
        adjacency.entry(source).or_default().push(destination);
    }
    let mut visited = HashSet::new();
    let mut visiting = HashSet::new();
    for start in adjacency.keys().copied().collect::<Vec<_>>() {
        if visited.contains(&start) {
            continue;
        }
        visiting.insert(start);
        let mut stack = vec![(start, 0usize)];
        while let Some((node, next_index)) = stack.last_mut() {
            let node = *node;
            let neighbors = adjacency
                .get(&node)
                .map_or(&[][..], |neighbors| neighbors.as_slice());
            if *next_index >= neighbors.len() {
                visiting.remove(&node);
                visited.insert(node);
                stack.pop();
                continue;
            }
            let next = neighbors[*next_index];
            *next_index += 1;
            if visiting.contains(&next) {
                return true;
            }
            if !visited.contains(&next) {
                visiting.insert(next);
                stack.push((next, 0));
            }
        }
    }
    false
}

pub(crate) fn validate_audio_input_assignments(
    assignments: &[crate::project::TrackAudioInputAssignment],
    track_ids: &HashSet<u32>,
) -> Result<()> {
    if assignments.len() > MAX_PROJECT_TRACKS {
        bail!("project contains too many audio input assignments");
    }
    let mut assigned_tracks = HashSet::with_capacity(assignments.len());
    for assignment in assignments {
        let channels: HashSet<u16> = assignment.channels.iter().copied().collect();
        if assignment.track_id == 0
            || !track_ids.contains(&assignment.track_id)
            || !assigned_tracks.insert(assignment.track_id)
            || assignment.device_uid.as_ref().is_some_and(|uid| {
                uid.is_empty() || uid.len() > 512 || uid.chars().any(char::is_control)
            })
            || assignment.device_name.as_ref().is_some_and(|name| {
                name.trim().is_empty() || name.len() > 512 || name.chars().any(char::is_control)
            })
            || !(1..=32).contains(&assignment.channels.len())
            || assignment.channels.iter().any(|channel| *channel >= 32)
            || channels.len() != assignment.channels.len()
        {
            bail!("invalid or duplicate audio input assignment");
        }
    }
    Ok(())
}

impl ProjectDocument {
    /// Admission-only check for the derived render-target table. Native
    /// hydration rebuilds these targets after the shared `validate()` call,
    /// so this cannot live there without rejecting every fresh snapshot.
    /// Older documents may carry a shorter table; only the order of the
    /// entries they do carry has to be canonical.
    pub fn validate_persisted_render_targets(&self) -> Result<()> {
        let canonical = self
            .tracks
            .iter()
            .map(|track| format!("track:{}", track.id))
            .chain(std::iter::once("master".to_owned()))
            .collect::<Vec<_>>();
        let mut previous_index = None;
        for target in &self.render_targets {
            let Some(index) = canonical.iter().position(|id| id == &target.target_id) else {
                // `validate()` already rejects unknown target identities.
                continue;
            };
            if previous_index.is_some_and(|previous| index <= previous) {
                bail!("render targets are not in canonical track order");
            }
            previous_index = Some(index);
        }
        Ok(())
    }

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
        for base in &self.track_stack_base_volumes {
            if base.track_id == 0
                || !stack_member_track_ids.contains(&base.track_id)
                || !base_volume_track_ids.insert(base.track_id)
                || !base.base_volume.is_finite()
                || !(0.0..=2.0).contains(&base.base_volume)
            {
                bail!(
                    "invalid Track Stack base volume for track {}",
                    base.track_id
                );
            }
            let position = track_document_order[&base.track_id];
            if previous_base_position.is_some_and(|previous| position <= previous) {
                bail!("Track Stack base volumes are not in canonical document order");
            }
            previous_base_position = Some(position);
        }
        // An empty vector is the legacy representation. A partially populated
        // new-format vector is rejected instead of silently guessing a baseline
        // that may have been muted or clamped by the stack multiplier.
        if !self.track_stack_base_volumes.is_empty()
            && base_volume_track_ids != stack_member_track_ids
        {
            bail!("Track Stack base volumes do not cover every member track");
        }
        if self.key_signature_events.len() > 4096 {
            bail!("too many key signature events");
        }
        {
            let mut previous_beat: Option<f64> = None;
            for event in &self.key_signature_events {
                event.validate()?;
                if previous_beat.is_some_and(|previous| {
                    event.beat.total_cmp(&previous) != std::cmp::Ordering::Greater
                }) {
                    bail!("key signature events are not in canonical beat order");
                }
                previous_beat = Some(event.beat);
            }
        }
        if self.markers.len() > 65_536 {
            bail!("too many arrangement markers");
        }
        let mut marker_ids = HashSet::with_capacity(self.markers.len());
        // `upsert_marker` keeps the table sorted by (beat, id) and the
        // restore path now canonicalizes the same way, so a table in any
        // other order would come back reordered on the next save.
        let mut previous_marker: Option<&MarkerContract> = None;
        for marker in &self.markers {
            marker.validate()?;
            if !marker_ids.insert(marker.id) {
                bail!("duplicate arrangement marker id {}", marker.id);
            }
            if let Some(previous) = previous_marker {
                let descending = marker.beat.total_cmp(&previous.beat) == std::cmp::Ordering::Less
                    || (marker.beat.total_cmp(&previous.beat) == std::cmp::Ordering::Equal
                        && marker.id <= previous.id);
                if descending {
                    bail!("arrangement markers are not in canonical beat order");
                }
            }
            previous_marker = Some(marker);
        }
        // Batch 572: authored repeat sections — valid ranges,
        // unique ids, canonical (start, end, id) order, and no
        // overlaps (touching is fine), mirroring the restore
        // path's admission rules.
        if self.repeat_sections.len() > 1024 {
            bail!("too many repeat sections");
        }
        {
            let mut repeat_ids = HashSet::with_capacity(self.repeat_sections.len());
            let mut previous: Option<&crate::project_contracts::RepeatSectionContract> = None;
            for section in &self.repeat_sections {
                section.validate()?;
                if !repeat_ids.insert(section.id) {
                    bail!("duplicate repeat section id {}", section.id);
                }
                if let Some(previous) = previous {
                    let key = (section.start_beat, section.end_beat, section.id);
                    let prev_key = (previous.start_beat, previous.end_beat, previous.id);
                    let descending = key.0.total_cmp(&prev_key.0) == std::cmp::Ordering::Less
                        || (key.0.total_cmp(&prev_key.0) == std::cmp::Ordering::Equal
                            && (key.1.total_cmp(&prev_key.1) == std::cmp::Ordering::Less
                                || (key.1.total_cmp(&prev_key.1) == std::cmp::Ordering::Equal
                                    && key.2 <= prev_key.2)));
                    if descending {
                        bail!("repeat sections are not in canonical order");
                    }
                    if section.start_beat < previous.end_beat {
                        bail!("repeat sections overlap");
                    }
                }
                previous = Some(section);
            }
        }
        // Batch 602: drum lane name overrides — valid names,
        // unique pitches, canonical pitch order.
        if self.drum_lane_names.len() > 128 {
            bail!("too many drum lane name overrides");
        }
        {
            let mut pitches = std::collections::HashSet::with_capacity(self.drum_lane_names.len());
            let mut previous: Option<u8> = None;
            for lane in &self.drum_lane_names {
                lane.validate()?;
                if !pitches.insert(lane.pitch) {
                    bail!("duplicate drum lane name pitch {}", lane.pitch);
                }
                if previous.is_some_and(|prev| lane.pitch <= prev) {
                    bail!("drum lane names are not in canonical pitch order");
                }
                previous = Some(lane.pitch);
            }
        }
        // `restore_arranger_sections_json` rejects the whole snapshot for any
        // of these, and hydration rolls back the project when it does. Apply
        // the same admission rules while saving instead of at open time.
        if self.arranger_sections.len() > 256 {
            bail!("too many arranger sections");
        }
        let mut section_ids = HashSet::with_capacity(self.arranger_sections.len());
        for section in &self.arranger_sections {
            section.validate()?;
            if !section_ids.insert(section.id) {
                bail!("duplicate arranger section id {}", section.id);
            }
        }
        let mut sorted_sections = self.arranger_sections.clone();
        sorted_sections.sort_by_key(|section| (section.start_sample, section.end_sample));
        if sorted_sections
            .windows(2)
            .any(|pair| pair[1].start_sample < pair[0].end_sample)
        {
            bail!("arranger sections overlap");
        }
        // Restore now stores the timeline-sorted table (as upserts do), so
        // an out-of-order document would be rewritten on reload.
        if self.arranger_sections.windows(2).any(|pair| {
            (pair[1].start_sample, pair[1].end_sample) < (pair[0].start_sample, pair[0].end_sample)
        }) {
            bail!("arranger sections are not in canonical timeline order");
        }
        // Groove templates: the restore/upsert paths keep the table sorted
        // by id and reject anything `GrooveMapContract::validate` refuses,
        // so admission applies the same rules. No contract-version bump:
        // the field is skipped when empty, keeping legacy documents
        // byte-identical, and old builds ignore the key when present.
        if self.groove_templates.len() > 4096 {
            bail!("too many groove templates");
        }
        let mut groove_ids = HashSet::with_capacity(self.groove_templates.len());
        let mut groove_points_total = 0usize;
        let mut previous_groove_id = None;
        for groove in &self.groove_templates {
            groove.validate()?;
            if !groove_ids.insert(groove.id) {
                bail!("duplicate groove template id {}", groove.id);
            }
            if previous_groove_id.is_some_and(|previous| groove.id <= previous) {
                bail!("groove templates are not in canonical id order");
            }
            previous_groove_id = Some(groove.id);
            groove_points_total += groove.points.len();
            if groove_points_total > 1_000_000 {
                bail!("groove templates exceed the aggregate point limit");
            }
        }
        if self.vca_groups.len() > 2048 {
            bail!("too many VCA groups");
        }
        let mut aux_ids = HashSet::with_capacity(self.aux_track_ids.len());
        // Hydration remaps Aux IDs through the document track order and then
        // sorts the native IDs. A list in any other order would be rewritten
        // on the next save.
        let mut previous_aux_position = None;
        for aux_id in &self.aux_track_ids {
            if *aux_id == 0 || !aux_ids.insert(*aux_id) || !track_ids.contains(aux_id) {
                bail!("Aux track metadata references an invalid or duplicate track");
            }
            if !bus_track_ids.contains(aux_id) {
                bail!("Aux metadata references a non-bus track {}", aux_id);
            }
            let position = track_document_order[aux_id];
            if previous_aux_position.is_some_and(|previous| position <= previous) {
                bail!("Aux track IDs are not in canonical document order");
            }
            previous_aux_position = Some(position);
        }
        let mut vca_ids = HashSet::with_capacity(self.vca_groups.len());
        let mut previous_vca_id = None;
        for group in &self.vca_groups {
            group.validate()?;
            if !vca_ids.insert(group.id) || group.track_ids.iter().any(|id| !track_ids.contains(id))
            {
                bail!(
                    "VCA group {} contains an invalid or duplicate track",
                    group.id
                );
            }
            // The native VCA snapshot sorts groups by id, and the save
            // snapshot drops groups with no member tracks. A table in any
            // other order (or with an empty group) would come back
            // rewritten after a reload.
            if group.track_ids.is_empty() {
                bail!("VCA group {} has no member tracks", group.id);
            }
            if previous_vca_id.is_some_and(|previous| group.id <= previous) {
                bail!("VCA groups are not in canonical id order");
            }
            previous_vca_id = Some(group.id);
        }

        // Region IDs cross the FFI boundary without a track namespace. Keep
        // them globally unique so a reload cannot bind a command to the
        // wrong region when tracks are reordered or hydrated incrementally.
        let mut region_ids = HashSet::with_capacity(self.regions.len());
        let mut region_track_ids = std::collections::HashMap::with_capacity(self.regions.len());
        // A canonical save writes regions grouped by track in document
        // order, each track's regions sorted by start (the region store
        // inserts sorted by timeline start). Any other arrangement is
        // regrouped/re-sorted on load and the next save would rewrite it.
        let mut previous_region_order = None;
        for region in &self.regions {
            if region.id == 0 {
                bail!("region id must be non-zero");
            }
            if !track_ids.contains(&region.track_id) {
                bail!("region {} references an unknown track", region.id);
            }
            let region_order = (track_document_order[&region.track_id], region.start);
            if previous_region_order.is_some_and(|previous| region_order < previous) {
                bail!("project regions are not in canonical track/start order");
            }
            previous_region_order = Some(region_order);
            let region_path = std::path::Path::new(&region.path);
            if region.path.trim().is_empty()
                || region.path.contains('\0')
                || region.length == 0
                // The import cache refuses a path over 1 MiB before the region
                // can be added, which would abort the whole load.
                || region.path.len() > crate::audio_import_cache::MAX_PATH_BYTES
                // Hydration refuses a relative path that walks out of the
                // project directory before it touches the native graph.
                || (!region_path.is_absolute()
                    && region_path
                        .components()
                        .any(|component| component == std::path::Component::ParentDir))
            {
                bail!("region {} has invalid media data", region.id);
            }
            if region.start > u64::MAX - region.length {
                bail!("region {} exceeds the project timeline", region.id);
            }
            if region.base_length == 0 {
                if region.source_offset != 0 || region.base_source_offset != 0 {
                    bail!("region {} has source trim without a base length", region.id);
                }
            } else if region.source_offset < region.base_source_offset
                || region
                    .source_offset
                    .checked_sub(region.base_source_offset)
                    .and_then(|offset| {
                        offset.checked_add(if region.source_length > 0 {
                            region.source_length
                        } else {
                            region.length
                        })
                    })
                    .is_none_or(|end| end > region.base_length)
            {
                bail!("region {} source trim exceeds its source bounds", region.id);
            }
            if region.fade_in_samples > region.length
                || region.fade_out_samples > region.length
                || region.fade_in_shape > 3
                || region.fade_out_shape > 3
                || !region.clip_gain.is_finite()
                || !(0.0..=2.0).contains(&region.clip_gain)
                || !region.warp_ratio.is_finite()
                || !(0.5..=2.0).contains(&region.warp_ratio)
                || (region.source_sample_rate != 0 &&
                    !(8_000..=384_000).contains(&region.source_sample_rate))
                || !region.pitch_semitones.is_finite()
                || !(-24.0..=24.0).contains(&region.pitch_semitones)
                || !(1..=1024).contains(&region.loop_count)
                // The loop-count setter rejects a total that wraps u64. Match
                // that before the region is written, not after it is loaded.
                || region
                    .length
                    .checked_mul(u64::from(region.loop_count))
                    .and_then(|total| region.start.checked_add(total))
                    .is_none()
            {
                bail!("region {} contains invalid envelope data", region.id);
            }
            if region.base_length > 0 {
                let source_trim = region
                    .source_offset
                    .saturating_sub(region.base_source_offset);
                let source_rate = if region.source_sample_rate == 0 {
                    self.sample_rate
                } else {
                    f64::from(region.source_sample_rate)
                };
                let source_per_timeline = region.warp_ratio * source_rate / self.sample_rate;
                let timeline_trim = (source_trim as f64 / source_per_timeline).ceil();
                if !timeline_trim.is_finite()
                    || timeline_trim < 0.0
                    || timeline_trim > region.start as f64
                {
                    bail!(
                        "region {} trim offset exceeds its timeline position",
                        region.id
                    );
                }
            }
            if !region_ids.insert(region.id) {
                bail!("duplicate region id {}", region.id,);
            }
            // A reload installs the saved table through the native history
            // store, which refuses a zero id, an empty or oversized
            // operation, a non-finite parameter, and a table past its cap.
            // The step id is the project-facing identity, so it has to be
            // unique inside its region for an edit to name one step.
            if region.processing_history.len() > crate::region_processing_history::STEP_CAP {
                bail!("region {} has too many processing steps", region.id);
            }
            let mut step_ids = HashSet::with_capacity(region.processing_history.len());
            for step in &region.processing_history {
                if step.id == 0
                    || step.operation.is_empty()
                    || step.operation.len() > crate::region_processing_history::OPERATION_MAX
                    || !step.parameter.is_finite()
                    || !step_ids.insert(step.id)
                {
                    bail!("region {} has an invalid processing step", region.id);
                }
            }
            // `hirari_region_range_edits_apply` refuses a reversed range, one
            // past the region end, a non-finite or out-of-range gain, and
            // fades longer than the span. It upserts by (start, end), so a
            // saved duplicate would silently come back as a single entry.
            // It also sorts the table by start, so a document that is out of
            // order would be rewritten on the next save.
            if region.range_edits.len() > crate::region_processing::MAX_RANGE_EDITS {
                bail!("region {} has too many range edits", region.id);
            }
            let mut range_bounds = HashSet::with_capacity(region.range_edits.len());
            let mut previous_range_start = None;
            for edit in &region.range_edits {
                if edit.start >= edit.end
                    || edit.end > region.length
                    || !edit.gain.is_finite()
                    || !(0.0..=crate::region_processing::MAX_RANGE_EDIT_GAIN).contains(&edit.gain)
                    || edit.fade_in > edit.end - edit.start
                    || edit.fade_out > edit.end - edit.start
                    || !range_bounds.insert((edit.start, edit.end))
                    || previous_range_start.is_some_and(|previous| edit.start < previous)
                {
                    bail!("region {} has an invalid range edit", region.id);
                }
                previous_range_start = Some(edit.start);
            }
            // The note store's load normalizes a table instead of rejecting
            // it: it truncates to the cap, drops invalid segments and anchors,
            // and sorts segments and anchors by position. A saved table must
            // already be in that shape or those curves would come back
            // silently reordered or shorter.
            if region.audio_note_segments.len() > crate::vari_audio::MAX_NOTE_SEGMENTS {
                bail!("region {} has too many audio note segments", region.id);
            }
            let mut previous_segment: Option<&crate::project::ProjectAudioNoteSegment> = None;
            for segment in &region.audio_note_segments {
                if segment.anchors.len() > crate::audio_note_curve::MAX_NOTE_ANCHORS_PER_SEGMENT
                    || !segment.start_seconds.is_finite()
                    || !segment.end_seconds.is_finite()
                    || segment.end_seconds <= segment.start_seconds
                    || !segment.detected_pitch_cents.is_finite()
                    || !segment.pitch_offset_cents.is_finite()
                    || !segment.formant_offset_cents.is_finite()
                {
                    bail!("region {} has an invalid audio note segment", region.id);
                }
                if previous_segment.is_some_and(|previous| {
                    previous.start_seconds >= segment.start_seconds
                        || previous.end_seconds > segment.start_seconds
                }) {
                    bail!(
                        "region {} has out-of-order or overlapping audio note segments",
                        region.id
                    );
                }
                let mut previous_anchor_position = None;
                for anchor in &segment.anchors {
                    if !anchor.position_seconds.is_finite()
                        || !anchor.pitch_cents.is_finite()
                        || !anchor.formant_cents.is_finite()
                        || !(segment.start_seconds..=segment.end_seconds)
                            .contains(&anchor.position_seconds)
                        || previous_anchor_position
                            .is_some_and(|previous| anchor.position_seconds < previous)
                    {
                        bail!("region {} has an invalid audio note anchor", region.id);
                    }
                    previous_anchor_position = Some(anchor.position_seconds);
                }
                previous_segment = Some(segment);
            }
            region_track_ids.insert(region.id, region.track_id);
        }
        if self.warp_markers.len() > MAX_PROJECT_WARP_MARKERS {
            bail!("project contains too many region warp markers");
        }
        let regions_by_id = self
            .regions
            .iter()
            .map(|region| (region.id, region))
            .collect::<std::collections::HashMap<_, _>>();
        let mut warp_markers_by_region = std::collections::HashMap::<u32, usize>::new();
        let mut last_warp_marker = std::collections::HashMap::<u32, (u64, u64)>::new();
        for marker in &self.warp_markers {
            let region = regions_by_id
                .get(&marker.region_id)
                .copied()
                .ok_or_else(|| {
                    anyhow::anyhow!("warp marker references unknown region {}", marker.region_id)
                })?;
            let source_length = if region.source_length > 0 {
                region.source_length
            } else {
                region.length
            };
            let source_end = region
                .source_offset
                .checked_add(source_length)
                .ok_or_else(|| anyhow::anyhow!("region {} source range overflows", region.id))?;
            let timeline_end = region
                .start
                .checked_add(region.length)
                .ok_or_else(|| anyhow::anyhow!("region {} timeline range overflows", region.id))?;
            if marker.source_sample < region.source_offset
                || marker.source_sample > source_end
                || marker.timeline_sample < region.start
                || marker.timeline_sample > timeline_end
            {
                bail!(
                    "warp marker {} falls outside region {}",
                    marker.marker_id,
                    region.id
                );
            }
            // The native setter sorts each region's markers by timeline and
            // drops any that do not advance in both timelines. Checking a
            // sorted copy let an unsaved document through and the next save
            // then followed the store's order instead of the file's.
            if let Some((previous_timeline, previous_source)) =
                last_warp_marker.get(&marker.region_id).copied()
            {
                if marker.timeline_sample <= previous_timeline
                    || marker.source_sample <= previous_source
                {
                    bail!(
                        "region {} warp markers are not strictly monotonic in document order",
                        region.id
                    );
                }
            }
            last_warp_marker.insert(
                marker.region_id,
                (marker.timeline_sample, marker.source_sample),
            );
            *warp_markers_by_region.entry(marker.region_id).or_default() += 1;
        }
        // A canonical save writes regions in track order and each region's
        // markers in store order. Any other global arrangement is silently
        // regrouped on load, so the next save would rewrite the file.
        let canonical_order = self
            .regions
            .iter()
            .flat_map(|region| {
                self.warp_markers
                    .iter()
                    .filter(move |marker| marker.region_id == region.id)
            })
            .collect::<Vec<_>>();
        if canonical_order != self.warp_markers.iter().collect::<Vec<_>>() {
            bail!("project warp markers are not in canonical region order");
        }
        for (region_id, count) in warp_markers_by_region {
            // `set_warp_markers_with` refuses more than MAX_WARP_MARKER_EDITS
            // for a single region and the loader treats that refusal as a
            // rollback error.
            if count > crate::region_edit_host::MAX_WARP_MARKER_EDITS {
                bail!("region {region_id} contains too many warp markers");
            }
        }
        if self.hitpoints.len() > MAX_PROJECT_HITPOINTS {
            bail!("project contains too many region hitpoints");
        }
        let mut hitpoints_by_region = std::collections::HashMap::<u32, usize>::new();
        let mut previous_hitpoint: Option<(u32, u64)> = None;
        for hitpoint in &self.hitpoints {
            let region = regions_by_id
                .get(&hitpoint.region_id)
                .copied()
                .ok_or_else(|| {
                    anyhow::anyhow!("hitpoint references unknown region {}", hitpoint.region_id)
                })?;
            if !hitpoint.strength.is_finite() {
                bail!(
                    "hitpoint in region {} has a non-finite strength",
                    hitpoint.region_id
                );
            }
            let source_length = if region.source_length > 0 {
                region.source_length
            } else {
                region.length
            };
            let source_end = region
                .source_offset
                .checked_add(source_length)
                .ok_or_else(|| anyhow::anyhow!("region {} source range overflows", region.id))?;
            // Hitpoints are interior slice points: a point on either edge
            // would produce an empty slice on one side.
            if hitpoint.source_sample <= region.source_offset
                || hitpoint.source_sample >= source_end
            {
                bail!(
                    "hitpoint at {} falls outside the interior of region {}",
                    hitpoint.source_sample,
                    hitpoint.region_id
                );
            }
            if let Some(previous) = previous_hitpoint {
                if (hitpoint.region_id, hitpoint.source_sample) <= previous {
                    bail!("hitpoints are not strictly increasing in (region, source sample) order");
                }
            }
            previous_hitpoint = Some((hitpoint.region_id, hitpoint.source_sample));
            let count = hitpoints_by_region.entry(hitpoint.region_id).or_default();
            *count += 1;
            if *count > MAX_PROJECT_HITPOINTS_PER_REGION {
                bail!("region {} contains too many hitpoints", hitpoint.region_id);
            }
        }
        if self.clip_controller_events.len() > MAX_PROJECT_CLIP_CONTROLLER_EVENTS {
            bail!("project contains too many clip controller events");
        }
        let mut controllers_by_lane = std::collections::HashMap::<
            (u32, u32, crate::project_contracts::ClipControllerKind),
            usize,
        >::new();
        let mut previous_controller: Option<(
            u32,
            u32,
            crate::project_contracts::ClipControllerKind,
            u64,
        )> = None;
        for event in &self.clip_controller_events {
            event.validate()?;
            if !track_ids.contains(&event.track_id) {
                bail!(
                    "clip controller event references unknown track {}",
                    event.track_id
                );
            }
            if event.region_id != 0
                && region_track_ids.get(&event.region_id) != Some(&event.track_id)
            {
                bail!(
                    "clip controller event on track {} references unknown or mismatched region {}",
                    event.track_id,
                    event.region_id
                );
            }
            let key = (event.track_id, event.region_id, event.kind, event.sample);
            if let Some(previous) = previous_controller {
                if key <= previous {
                    bail!(
                        "clip controller events are not strictly increasing in (track, region, kind, sample) order"
                    );
                }
            }
            previous_controller = Some(key);
            let count = controllers_by_lane
                .entry((event.track_id, event.region_id, event.kind))
                .or_default();
            *count += 1;
            if *count > MAX_PROJECT_CLIP_CONTROLLER_EVENTS_PER_LANE {
                bail!(
                    "track {} region {} controller lane contains too many events",
                    event.track_id,
                    event.region_id
                );
            }
        }
        let mut pattern_regions = HashSet::with_capacity(self.step_sequencer_patterns.len()); // set of (track_id, region_id)
        for pattern in &self.step_sequencer_patterns {
            let Some(track) = self
                .tracks
                .iter()
                .find(|track| track.id == pattern.track_id)
            else {
                bail!("step-sequencer pattern references an unknown track");
            };
            let unique_pitches = pattern.lane_pitches.iter().copied().collect::<HashSet<_>>();
            if !matches!(track.track_type.as_str(), "Midi" | "MIDI" | "Instrument")
                || pattern.lane_pitches.iter().any(|pitch| *pitch > 127)
                || unique_pitches.len() != pattern.lane_pitches.len()
                || !matches!(pattern.resolution, 4 | 8 | 16 | 32 | 64)
                || pattern.feel > 2
                || pattern
                    .lane_steps
                    .iter()
                    .any(|steps| *steps == 0 || *steps > 128)
            {
                bail!("step-sequencer pattern settings are invalid");
            }
            // `region_id == 0` is a track-scoped pattern: the track's MIDI
            // note content is the grid, so no audio/MIDI region is required.
            // A bound pattern requires an existing region on the same track.
            if pattern.region_id != 0 {
                let Some(region_track_id) = region_track_ids.get(&pattern.region_id) else {
                    bail!("step-sequencer pattern references an unknown region");
                };
                if *region_track_id != pattern.track_id {
                    bail!("step-sequencer pattern references a different track's region");
                }
            }
            if !pattern_regions.insert((pattern.track_id, pattern.region_id)) {
                bail!("step-sequencer pattern duplicates the scope of another pattern");
            }
        }
        let mut plugin_slots = HashSet::with_capacity(self.plugin_instances.len());
        for plugin in &self.plugin_instances {
            let Some(track) = self.tracks.iter().find(|track| track.id == plugin.track_id) else {
                bail!(
                    "plugin instance {} references unknown track {}",
                    plugin.instance_id,
                    plugin.track_id
                );
            };
            if plugin.track_id == 0 {
                bail!("plugin instance {} has no track", plugin.instance_id);
            }
            if crate::parse_plugin_instance_id(&plugin.instance_id)
                != Some((plugin.track_id, plugin.slot_index))
            {
                bail!(
                    "plugin instance {} has an identity that does not match its track slot",
                    plugin.instance_id
                );
            }
            let slot_index = plugin.slot_index as usize;
            if slot_index >= track.plugin_types.len() {
                bail!(
                    "plugin instance {} references missing slot {} on track {}",
                    plugin.instance_id,
                    plugin.slot_index,
                    plugin.track_id
                );
            }
            if !plugin_slots.insert((plugin.track_id, plugin.slot_index)) {
                bail!(
                    "duplicate plugin slot {} on track {}",
                    plugin.slot_index,
                    plugin.track_id
                );
            }
            let is_sandbox = track.plugin_types[slot_index] == u32::MAX;
            if is_sandbox {
                let sandbox_ordinal = track
                    .plugin_types
                    .iter()
                    .take(slot_index)
                    .filter(|plugin_type| **plugin_type == u32::MAX)
                    .count();
                if track.sandbox_plugin_paths.get(sandbox_ordinal) != Some(&plugin.bundle_path)
                    || track.sandbox_plugin_states.get(sandbox_ordinal) != Some(&plugin.state_blob)
                {
                    bail!(
                        "plugin instance {} disagrees with its sandbox slot state",
                        plugin.instance_id
                    );
                }
            } else if plugin.format != crate::project_contracts::PluginFormat::BuiltIn
                || track.plugin_states.get(slot_index) != Some(&plugin.state_blob)
            {
                bail!(
                    "plugin instance {} disagrees with its builtin slot state",
                    plugin.instance_id
                );
            }
            if track.plugin_parameter_values.get(slot_index) != Some(&plugin.parameter_values)
                || track.plugin_bypasses.get(slot_index) != Some(&plugin.bypassed)
                || track.plugin_gui_states.get(slot_index) != Some(&plugin.gui_state)
            {
                bail!(
                    "plugin instance {} disagrees with its slot controls",
                    plugin.instance_id
                );
            }
        }
        // Hydration derives `plugin_instances` from the live insert arrays in
        // track/slot order and ignores a hand-edited table. Require the exact
        // slot sequence so a saved document cannot come back rewritten.
        let expected_plugin_slots = self
            .tracks
            .iter()
            .flat_map(|track| {
                (0..track.plugin_types.len()).map(move |slot| (track.id, slot as u32))
            })
            .collect::<Vec<_>>();
        let actual_plugin_slots = self
            .plugin_instances
            .iter()
            .map(|plugin| (plugin.track_id, plugin.slot_index))
            .collect::<Vec<_>>();
        if actual_plugin_slots != expected_plugin_slots {
            bail!("plugin instances are not in canonical track/slot order");
        }
        let automation_points = self.tracks.iter().try_fold(0usize, |total, track| {
            let count = track
                .volume_automation
                .len()
                .checked_add(track.pan_automation.len())
                .and_then(|count| count.checked_add(track.track_delay_automation.len()))
                .and_then(|count| {
                    count.checked_add(
                        track
                            .plugin_automation
                            .iter()
                            .try_fold(0usize, |subtotal, lane| {
                                subtotal.checked_add(lane.points.len())
                            })?,
                    )
                })
                .ok_or_else(|| anyhow::anyhow!("automation point count overflow"))?;
            total
                .checked_add(count)
                .ok_or_else(|| anyhow::anyhow!("automation point count overflow"))
        })?;
        if automation_points > MAX_PROJECT_REGIONS {
            bail!("project contains too many automation points");
        }
        for track in &self.tracks {
            let mut plugin_lanes = HashSet::with_capacity(track.plugin_automation.len());
            for lane in &track.plugin_automation {
                if lane.plugin_index as usize >= track.plugin_types.len()
                    || lane.points.len() > crate::automation_edit_host::MAX_PLUGIN_POINTS
                    || !lane.validate()
                    || !plugin_lanes.insert((lane.plugin_index, lane.parameter_id))
                {
                    bail!(
                        "track {} contains an invalid or duplicate plugin automation lane",
                        track.id
                    );
                }
            }
            for (points, min_value, max_value, packed_limit) in [
                (
                    &track.volume_automation,
                    0.0f32,
                    2.0f32,
                    crate::automation_edit_host::MAX_READ_POINTS,
                ),
                (
                    &track.pan_automation,
                    -1.0f32,
                    1.0f32,
                    crate::automation_edit_host::MAX_READ_POINTS,
                ),
                (
                    &track.track_delay_automation,
                    0.0f32,
                    1.0f32,
                    crate::automation_edit_host::MAX_DELAY_POINTS,
                ),
            ] {
                let mut previous = None;
                for point in points {
                    point.validate()?;
                    if !(min_value..=max_value).contains(&point.value) {
                        bail!(
                            "track {} automation value is outside its parameter range",
                            track.id
                        );
                    }
                    if previous.is_some_and(|time| point.time <= time) {
                        bail!(
                            "track {} automation points are not strictly ordered",
                            track.id
                        );
                    }
                    previous = Some(point.time);
                }
                if packed_automation_points(points) > packed_limit {
                    bail!(
                        "track {} automation lane exceeds the native point limit",
                        track.id
                    );
                }
            }
        }
        // The realtime note store restores at most 100,000 notes and refuses
        // the whole batch above that, which aborts the project load.
        if self.midi_notes.len() > 100_000 {
            bail!("project contains too many MIDI notes");
        }
        for note in &self.midi_notes {
            note.validate()?;
            if note.probability > 100 || note.repeat_count == 0 {
                bail!("MIDI note probability/repeat attributes are invalid");
            }
            if note.lyric.len() > 1_024 || note.lyric.contains('\0') {
                bail!("MIDI note lyric must be at most 1024 bytes and contain no NUL");
            }
            if !track_ids.contains(&note.track_id) {
                bail!("MIDI note references unknown track {}", note.track_id);
            }
            if note.region_id != 0 && region_track_ids.get(&note.region_id) != Some(&note.track_id)
            {
                bail!(
                    "MIDI note on track {} references unknown or mismatched region {}",
                    note.track_id,
                    note.region_id
                );
            }
        }
        if self.chord_track.len() > MAX_PROJECT_REGIONS {
            bail!("project contains too many chord events");
        }
        let mut previous_chord_tick = None;
        for chord in &self.chord_track {
            if previous_chord_tick.is_some_and(|tick| chord.tick < tick)
                || chord.root > 127
                || chord.intervals.len() > 32
                || chord.intervals.iter().any(|interval| *interval > 127)
                || chord.name.trim().is_empty()
                || chord.name.chars().count() > 128
                || chord.name.contains('\0')
            {
                bail!("invalid chord-track event");
            }
            previous_chord_tick = Some(chord.tick);
        }
        if self.tempo_events.len() > 65_536 {
            bail!("project contains too many tempo events");
        }
        let mut previous_beat = None;
        for event in &self.tempo_events {
            event.validate()?;
            if previous_beat.is_some_and(|beat| event.beat <= beat) {
                bail!("tempo events are not strictly ordered");
            }
            previous_beat = Some(event.beat);
        }
        if self.time_signature_events.len() > 65_536 {
            bail!("project contains too many time signature events");
        }
        let mut previous_signature_beat = None;
        for event in &self.time_signature_events {
            event.validate()?;
            if previous_signature_beat.is_some_and(|beat| event.beat <= beat) {
                bail!("time signature events are not strictly ordered");
            }
            previous_signature_beat = Some(event.beat);
        }
        validate_contracts(
            &self.plugin_instances,
            &self.midi_learn_mappings,
            &self.macro_mappings,
            &self.warp_markers,
            &self.render_targets,
        )?;
        // Render targets are rebuilt from the live track list on hydration and
        // on every canonical save. Refuse a hand-edited target that would be
        // silently replaced by that rebuild instead of round-tripping.
        for target in &self.render_targets {
            match &target.kind {
                crate::project_contracts::RenderTargetKind::Master => {
                    if target.target_id != "master" || target.source_id != 0 {
                        bail!("master render target has an invalid identity");
                    }
                }
                crate::project_contracts::RenderTargetKind::Track
                | crate::project_contracts::RenderTargetKind::Bus => {
                    if target.target_id != format!("track:{}", target.source_id)
                        || !track_ids.contains(&target.source_id)
                    {
                        bail!("render target {} has an invalid source", target.target_id);
                    }
                    let is_bus_kind = matches!(
                        &target.kind,
                        crate::project_contracts::RenderTargetKind::Bus
                    );
                    if is_bus_kind != bus_track_ids.contains(&target.source_id) {
                        bail!("render target {} has the wrong kind", target.target_id);
                    }
                }
            }
        }
        // Hydration remaps every persisted target through the strict
        // `track:N:slot:M` parser, and runtime fan-out skips non-numeric
        // plugin parameters and malformed macro targets. Admission has to
        // reject those states before the write, or the project opens with
        // silently dead mappings (or fails to open at all).
        let plugin_slots: HashSet<(u32, u32)> = self
            .plugin_instances
            .iter()
            .filter_map(|plugin| {
                (plugin.track_id != 0 && track_ids.contains(&plugin.track_id))
                    .then_some((plugin.track_id, plugin.slot_index))
            })
            .collect();
        for mapping in &self.macro_mappings {
            let Some((track_id, slot)) =
                crate::parse_plugin_instance_id(&mapping.target_instance_id)
            else {
                bail!(
                    "macro mapping {} targets an invalid plugin instance",
                    mapping.mapping_id
                );
            };
            if !plugin_slots.contains(&(track_id, slot))
                || mapping.target_parameter_id.parse::<u32>().is_err()
            {
                bail!(
                    "macro mapping {} has an unrepresentable target",
                    mapping.mapping_id
                );
            }
        }
        for mapping in &self.midi_learn_mappings {
            if let Some(macro_index) = mapping.target_instance_id.strip_prefix("macro:") {
                if macro_index
                    .parse::<u32>()
                    .is_ok_and(|index| index < crate::macro_mapping::MAX_MACROS as u32)
                    && mapping.target_parameter_id == "value"
                {
                    continue;
                }
                bail!(
                    "MIDI mapping {} targets an invalid macro",
                    mapping.mapping_id
                );
            }
            let Some((track_id, slot)) =
                crate::parse_plugin_instance_id(&mapping.target_instance_id)
            else {
                bail!(
                    "MIDI mapping {} targets an invalid plugin instance",
                    mapping.mapping_id
                );
            };
            if !plugin_slots.contains(&(track_id, slot))
                || mapping.target_parameter_id.parse::<u32>().is_err()
            {
                bail!(
                    "MIDI mapping {} has an unrepresentable target",
                    mapping.mapping_id
                );
            }
        }
        if self.macro_values.len() > crate::macro_mapping::MAX_MACROS
            || self
                .macro_values
                .iter()
                .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
        {
            bail!("project contains invalid Macro control values");
        }
        if self.hardware_inserts.len() > 256 {
            bail!("project contains too many hardware inserts");
        }
        for insert in &self.hardware_inserts {
            insert.validate().map_err(|error| anyhow::anyhow!(error))?;
        }
        if self.mix_snapshots.len() > MAX_PROJECT_TRACKS {
            bail!("project contains too many mixer snapshots");
        }
        let mut snapshot_names = HashSet::with_capacity(self.mix_snapshots.len());
        for snapshot in &self.mix_snapshots {
            let name = snapshot.name.trim();
            if name.is_empty()
                || snapshot.name.chars().any(char::is_control)
                || snapshot.name.len() > 128
            {
                bail!("project contains a mixer snapshot with an invalid name");
            }
            // `restore_snapshot` resolves by trimmed, ASCII-case-insensitive
            // name, so a duplicate would make the second snapshot unreachable.
            if !snapshot_names.insert(name.to_ascii_lowercase()) {
                bail!("project contains duplicate mixer snapshot names");
            }
            if snapshot.parameter_states.len() > MAX_PROJECT_PLUGIN_INSTANCES {
                bail!("project contains too many mixer snapshot parameters");
            }
            for (parameter_id, value) in &snapshot.parameter_states {
                // Slots are `track_id * 4 + {0:volume, 1:pan, 2:mute, 3:solo}`:
                // capture writes volume/pan from the layout and mute/solo as
                // 0.0/1.0, and recall applies each slot through its own setter
                // gate. The save gate must match per slot, or a value such as
                // a negative volume or a fractional mute saves cleanly and is
                // then silently dropped on recall.
                let slot_valid = match parameter_id % 4 {
                    0 => (0.0..=2.0).contains(value),
                    1 => (-1.0..=1.0).contains(value),
                    _ => *value == 0.0 || *value == 1.0,
                };
                if parameter_id / 4 == 0 || !value.is_finite() || !slot_valid {
                    bail!("project contains an invalid mixer snapshot parameter");
                }
            }
            if snapshot.plugin_states.len() > MAX_PROJECT_PLUGIN_INSTANCES {
                bail!("project contains too many mixer snapshot plugin states");
            }
            for plugin in &snapshot.plugin_states {
                if plugin.track_id == 0
                    || plugin.parameters.len() > 65_536
                    || plugin.parameters.iter().any(|value| !value.is_finite())
                {
                    bail!("project contains an invalid mixer snapshot plugin state");
                }
            }
            // `SnapshotOrchestrator::audit` refuses oversized or NUL-bearing
            // routing state; hydration installs the store directly instead of
            // calling the orchestrator, so the save gate has to carry the rule.
            if snapshot.routing_state.len() > 1_048_576 || snapshot.routing_state.contains('\0') {
                bail!("project contains malformed mixer snapshot routing state");
            }
            if serde_json::from_str::<serde_json::Value>(&snapshot.routing_state)
                .ok()
                .and_then(|routes| routes.as_array().cloned())
                .is_none()
            {
                bail!("project contains malformed mixer snapshot routing state");
            }
        }
        if let Some(document) = &self.ara2_document {
            // Hydration installs the endpoint snapshot directly, so the
            // admission gate carries the endpoint's own rules.
            if let Err(error) = document.validate() {
                bail!("project contains invalid ARA2 document state: {error}");
            }
        }
        Ok(())
    }

    /// File-backed admission that `save_atomic` applies before writing. The
    /// path-free `validate` also runs on load, where the cache path is resolved
    /// against the project being opened instead.
    pub(crate) fn validate_freeze_cache_files(&self, project_path: &str) -> Result<()> {
        let project_parent = std::path::Path::new(project_path)
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."));
        for artifact in &self.freeze_artifacts {
            let cache_path = std::path::Path::new(&artifact.path);
            let resolved = if cache_path.is_absolute() || cache_path.is_file() {
                cache_path.to_path_buf()
            } else {
                project_parent.join(cache_path)
            };
            let bytes = std::fs::read(&resolved).map_err(|error| {
                anyhow::anyhow!(
                    "freeze cache missing for track {} ({}): {}",
                    artifact.track_id,
                    resolved.display(),
                    error
                )
            })?;
            let checksum = crate::persistence::PersistenceOrchestrator::calculate_checksum(&bytes);
            if checksum != artifact.content_checksum {
                bail!(
                    "freeze cache checksum mismatch for track {}",
                    artifact.track_id
                );
            }
        }
        Ok(())
    }

    /// File-backed admission that `save_atomic` applies before writing. The
    /// loader resolves relative region paths against the directory containing
    /// the project and refuses assets that cannot be reopened from there, so
    /// a document that carries a missing or escaping asset must not be written
    /// as if it were loadable.
    pub(crate) fn validate_region_asset_files(&self, project_path: &str) -> Result<()> {
        let project_parent = std::path::Path::new(project_path)
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        let canonical_project_parent = std::fs::canonicalize(project_parent).map_err(|error| {
            anyhow::anyhow!("failed to resolve project directory for region assets: {error}")
        })?;
        for region in &self.regions {
            let asset_path = std::path::Path::new(&region.path);
            let resolved = if asset_path.is_absolute() {
                asset_path.to_path_buf()
            } else {
                canonical_project_parent.join(asset_path)
            };
            // Followed metadata: a final-component symlink to a regular
            // file is legitimate media (sample-library farms, a cache
            // relocated by hand), matching the WAV/freeze read gates —
            // the canonical target is validated just below, and for a
            // relative stored path it must still stay inside the
            // project directory. A broken symlink fails here as
            // missing, naming the resolved asset.
            let metadata = std::fs::metadata(&resolved).map_err(|error| {
                anyhow::anyhow!(
                    "region {} asset is missing ({}): {}",
                    region.id,
                    resolved.display(),
                    error
                )
            })?;
            if !metadata.is_file() {
                bail!(
                    "region {} asset must resolve to a regular file: {}",
                    region.id,
                    resolved.display()
                );
            }
            let canonical_asset = std::fs::canonicalize(&resolved).map_err(|error| {
                anyhow::anyhow!(
                    "failed to resolve region {} asset {}: {}",
                    region.id,
                    resolved.display(),
                    error
                )
            })?;
            if !asset_path.is_absolute() && !canonical_asset.starts_with(&canonical_project_parent)
            {
                bail!(
                    "region {} asset escapes the project directory: {}",
                    region.id,
                    region.path
                );
            }
            let canonical_metadata = std::fs::metadata(&canonical_asset).map_err(|error| {
                anyhow::anyhow!(
                    "failed to inspect region {} asset {}: {}",
                    region.id,
                    resolved.display(),
                    error
                )
            })?;
            if !canonical_metadata.is_file() {
                bail!(
                    "region {} asset must resolve to a regular file: {}",
                    region.id,
                    resolved.display()
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "project_validation_decoder_contract_replacements.rs"]
mod decoder_contract_replacements;

#[cfg(test)]
mod mixer_snapshot_parameter_range_tests {
    use super::ProjectDocument;
    use std::collections::BTreeMap;

    fn snapshot_document(parameter_states: BTreeMap<u32, f32>) -> ProjectDocument {
        let mut document = ProjectDocument::from_layout_json(
            "Demo",
            128.0,
            48_000.0,
            r#"[{"id": 12, "name": "Lead", "type": "Midi"}]"#,
        )
        .expect("well-formed layout should hydrate");
        assert!(document.validate().is_ok());
        document.mix_snapshots = vec![crate::snapshots::MixSnapshot {
            name: "Scene".to_string(),
            parameter_states,
            plugin_states: Vec::new(),
            routing_state: "[]".to_string(),
        }];
        document
    }

    #[test]
    fn snapshot_slot_bounds_accept_what_capture_writes() {
        // Track 12: slots are volume, pan, mute, solo at their extremes.
        for states in [
            BTreeMap::from([(48, 2.0), (49, -1.0), (50, 1.0), (51, 0.0)]),
            BTreeMap::from([(48, 0.0), (49, 1.0), (50, 0.0), (51, 1.0)]),
        ] {
            assert!(
                snapshot_document(states).validate().is_ok(),
                "in-range slot values must validate"
            );
        }
    }

    #[test]
    fn snapshot_slot_values_outside_their_range_are_refused() {
        for (parameter_id, value, label) in [
            (48, -0.5, "negative volume"),
            (48, 2.5, "volume above 2"),
            (49, 1.5, "pan above 1"),
            (49, -1.5, "pan below -1"),
            (50, 0.5, "fractional mute"),
            (50, 2.0, "mute above 1"),
            (51, -1.0, "negative solo"),
            (48, f32::NAN, "non-finite volume"),
        ] {
            let err = snapshot_document(BTreeMap::from([(parameter_id, value)]))
                .validate()
                .expect_err("an out-of-range slot value must not validate");
            assert!(
                err.to_string().contains("invalid mixer snapshot parameter"),
                "{label}: unexpected rejection: {err}"
            );
        }
    }
}
