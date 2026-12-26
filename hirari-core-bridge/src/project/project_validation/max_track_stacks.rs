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
}include!("validate_persisted_render_targets.rs");
include!("validate.rs");
include!("validate_freeze_cache_files.rs");


#[cfg(test)]
#[path = "../project_validation_decoder_contract_replacements.rs"]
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
