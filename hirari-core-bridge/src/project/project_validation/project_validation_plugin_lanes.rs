(|| {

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
    
})()
