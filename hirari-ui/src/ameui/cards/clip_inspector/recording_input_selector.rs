

impl HirariAmeApp {

    fn recording_input_selector(&self, track_id: u32, recordable: bool, width: u32) -> View {
        let core = self.core.clone();
        let assignments = self.recording_inputs.clone();
        let feedback = self.transport_feedback.clone();
        let recording = self.recording_active.clone();
        let current = assignments
            .get()
            .into_iter()
            .find(|input| input.track_id == track_id);
        let (uid, channel_count) = core.as_ref().map_or((String::new(), 0), |core| {
            (
                core.audio_input_device_uid(),
                core.get_audio_input_channel_count().min(32),
            )
        });
        let channel_names = match &core {
            Some(core) => core.audio_device_input_channel_names(&uid),
            None => Vec::new(),
        };
        // With no device attached the project can still be prepared offline.
        let available_choices = if channel_count == 0 {
            32
        } else {
            channel_count
        };
        let default_label = if channel_count == 0 {
            "Default".to_owned()
        } else if channel_count == 1 {
            format!("Default · {}", recording_input_label(&[0], &channel_names))
        } else {
            format!(
                "Default · {}",
                recording_input_label(&[0, 1], &channel_names)
            )
        };
        let mut choices = vec![SelectOption::new("default", default_label)];
        let mut routes = Vec::new();
        for channel in 0..available_choices {
            routes.push(vec![channel]);
        }
        for channel in 0..available_choices.saturating_sub(1) {
            routes.push(vec![channel, channel + 1]);
        }
        if !recordable {
            choices = vec![SelectOption::new("none", "—")];
            routes.clear();
        }
        choices.extend(routes.iter().map(|channels| {
            SelectOption::new(
                recording_input_id(channels),
                recording_input_label(channels, &channel_names),
            )
        }));
        let selected = match current.filter(|_| recordable) {
            Some(input) => {
                let mismatched_device = input
                    .device_uid
                    .as_deref()
                    .is_some_and(|saved| saved != uid);
                let missing_channels =
                    channel_count > 0 && !input.is_available(&uid, channel_count);
                if !mismatched_device && !missing_channels && routes.contains(&input.channels) {
                    recording_input_id(&input.channels)
                } else {
                    let label = recording_input_label(&input.channels, &channel_names);
                    let label = if mismatched_device || missing_channels {
                        format!("{label} · Missing")
                    } else {
                        label
                    };
                    choices.push(SelectOption::new("saved", label));
                    "saved".to_owned()
                }
            }
            None if recordable => "default".to_owned(),
            None => "none".to_owned(),
        };
        let select = SelectView::new(selected, choices)
            .action_id(format!("inspector.recording_input.{track_id}"))
            .searchable(true)
            .disabled(recording.get() || !recordable || core.is_none())
            .on_change(move |value| {
                let Some(core) = core.as_ref() else { return };
                if recording.get() || core.recording_preview_active() || value == "saved" {
                    return;
                }
                let route = routes
                    .iter()
                    .find(|route| recording_input_id(route) == value);
                let changed = if value == "default" {
                    core.clear_track_audio_input_assignment(track_id)
                } else if let Some(route) = route {
                    let uid = core.audio_input_device_uid();
                    let channels = core.get_audio_input_channel_count();
                    if channels != 0 && route.iter().any(|channel| *channel >= channels) {
                        feedback.set(Some("The selected audio input is unavailable".to_owned()));
                        return;
                    }
                    let name = core.audio_input_device_name();
                    core.set_track_audio_input_assignment(
                        track_id,
                        (!uid.is_empty()).then_some(uid.as_str()),
                        (!name.is_empty()).then_some(name.as_str()),
                        route,
                    )
                } else {
                    false
                };
                if !changed {
                    feedback.set(Some("Audio input change FAILED".to_owned()));
                    return;
                }
                assignments.set(core.audio_input_assignments());
                // Re-point the monitor focus at the new pair under the
                // track's stored mode (read live from the engine, not
                // the session tuple): Auto/In keep the new pair staged
                // so the gate hears the chosen input; Off stays silent.
                if let Some(mode) = core
                    .track_input_monitor_mode(track_id)
                    .filter(|mode| *mode != 2)
                {
                    let count = core.get_audio_input_channel_count();
                    let left = route.map_or(0, |route| route[0]);
                    let right = route.map_or(u16::from(count > 1), |route| {
                        *route.get(1).unwrap_or(&route[0])
                    });
                    engine_checked(
                        core.set_track_input_monitor_mode_channels(
                            track_id,
                            mode,
                            u32::from(left),
                            u32::from(right),
                        ),
                        "Audio input monitor",
                        |msg| feedback.set(Some(msg)),
                    );
                }
            });
        View::from(select).frame(Some(width), Some(28))
    }
}
