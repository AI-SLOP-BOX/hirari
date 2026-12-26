(|| {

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
    include!("project_validation_plugin_lanes.rs")

})()
