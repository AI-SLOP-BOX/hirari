

pub(crate) unsafe fn write_track(writer: &mut LayoutWriter, track: &HirariLayoutTrack) -> bool {
    if writer.cancelled() {
        return false;
    }
    let name = match unsafe { string_bytes(&track.name) } {
        Some(name) => name,
        None => return false,
    };
    let frozen_path = match unsafe { string_bytes(&track.frozen_path) } {
        Some(path) => path,
        None => return false,
    };
    let expression_map = match unsafe { string_bytes(&track.expression_map_json) } {
        Some(json) => json,
        None => return false,
    };
    let expression_map_pro = match unsafe { string_bytes(&track.expression_map_pro_json) } {
        Some(json) => json,
        None => return false,
    };
    let volume_automation =
        match unsafe { optional_slice(track.volume_automation, track.volume_automation_count) } {
            Some(points) => points,
            None => return false,
        };
    let pan_automation =
        match unsafe { optional_slice(track.pan_automation, track.pan_automation_count) } {
            Some(points) => points,
            None => return false,
        };
    let delay_automation = match unsafe {
        optional_slice(
            track.track_delay_automation,
            track.track_delay_automation_count,
        )
    } {
        Some(points) => points,
        None => return false,
    };
    let lanes =
        match unsafe { optional_slice(track.plugin_automation, track.plugin_automation_count) } {
            Some(lanes) => lanes,
            None => return false,
        };
    let plugin_types = match unsafe { optional_slice(track.plugin_types, track.plugin_type_count) }
    {
        Some(types) => types,
        None => return false,
    };
    let bypass = match unsafe { optional_slice(track.plugin_bypass, plugin_types.len()) } {
        Some(bypass) => bypass,
        None => return false,
    };
    let parameters = match unsafe { optional_slice(track.plugin_parameters, plugin_types.len()) } {
        Some(parameters) => parameters,
        None => return false,
    };
    let states = match unsafe { optional_slice(track.plugin_states, track.plugin_state_count) } {
        Some(states) => states,
        None => return false,
    };
    let gui_states =
        match unsafe { optional_slice(track.plugin_gui_states, track.plugin_gui_state_count) } {
            Some(states) => states,
            None => return false,
        };
    let sandbox_paths = match unsafe {
        optional_slice(track.sandbox_plugin_paths, track.sandbox_plugin_path_count)
    } {
        Some(paths) => paths,
        None => return false,
    };
    let sandbox_states = match unsafe {
        optional_slice(
            track.sandbox_plugin_states,
            track.sandbox_plugin_state_count,
        )
    } {
        Some(states) => states,
        None => return false,
    };
    let regions = match unsafe { optional_slice(track.regions, track.region_count) } {
        Some(regions) => regions,
        None => return false,
    };
    for state in states {
        if unsafe { optional_slice(state.bytes, state.count) }.is_none() {
            return false;
        }
    }
    for state in sandbox_states {
        if unsafe { optional_slice(state.bytes, state.count) }.is_none() {
            return false;
        }
    }
    for state in gui_states {
        if unsafe { optional_slice(state.bytes, state.count) }.is_none() {
            return false;
        }
    }
    for path in sandbox_paths {
        if unsafe { optional_slice(path.data, path.len) }.is_none() {
            return false;
        }
    }

    let type_name: &[u8] = match track.track_type {
        1 => b"Midi",
        2 => b"Instrument",
        3 => b"Bus",
        4 => b"Vocal",
        5 => b"Video",
        _ => b"Audio",
    };

    writer.raw(b"{\"id\":");
    writer.raw(track.id.to_string().as_bytes());
    writer.raw(b",\"name\":\"");
    writer.text(name);
    writer.raw(b"\",\"type\":\"");
    writer.raw(type_name);
    writer.raw(b"\",\"volume\":");
    writer.number32(track.volume);
    writer.raw(b",\"pan\":");
    writer.number32(track.pan);
    writer.raw(b",\"spatial_x\":");
    writer.number32(track.spatial_x);
    writer.raw(b",\"spatial_y\":");
    writer.number32(track.spatial_y);
    writer.raw(b",\"spatial_z\":");
    writer.number32(track.spatial_z);
    // A zeroed fixture (Default layout tracks predating the fields) is
    // treated as the neutral scale 1.0, so default layouts keep the
    // legacy byte-identical form.
    let midi_velocity_scale = if (0.25..=4.0).contains(&track.midi_velocity_scale) {
        track.midi_velocity_scale
    } else {
        1.0
    };
    let midi_velocity_compression =
        if (0.0..=1.0).contains(&track.midi_velocity_compression) {
            track.midi_velocity_compression
        } else {
            0.0
        };
    let midi_velocity_limit = if (1.0..=127.0).contains(&track.midi_velocity_limit) {
        track.midi_velocity_limit
    } else {
        127.0
    };
    if track.midi_transpose != 0.0
        || track.midi_velocity_shift != 0.0
        || (midi_velocity_scale - 1.0).abs() > 1.0e-9
        || midi_velocity_compression != 0.0
        || (midi_velocity_limit - 127.0).abs() > 1.0e-9
    {
        writer.raw(b",\"midi_transpose\":");
        writer.number32(track.midi_transpose);
        writer.raw(b",\"midi_velocity_shift\":");
        writer.number32(track.midi_velocity_shift);
        writer.raw(b",\"midi_velocity_scale\":");
        writer.number32(midi_velocity_scale);
        writer.raw(b",\"midi_velocity_compression\":");
        writer.number32(midi_velocity_compression);
        writer.raw(b",\"midi_velocity_limit\":");
        writer.number32(midi_velocity_limit);
    }
    writer.raw(b",\"mute\":");
    writer.boolean(track.muted);
    writer.raw(b",\"solo\":");
    writer.boolean(track.solo);
    writer.raw(b",\"record_armed\":");
    writer.boolean(track.record_armed);
    writer.raw(b",\"phase_invert\":");
    writer.boolean(track.phase_inverted);
    writer.raw(b",\"track_delay_samples\":");
    writer.raw(track.track_delay_samples.to_string().as_bytes());
    writer.raw(b",\"frozen\":");
    writer.boolean(track.frozen);
    writer.raw(b",\"frozen_total_samples\":");
    writer.raw(track.frozen_total_samples.to_string().as_bytes());
    writer.raw(b",\"frozen_sample_rate\":");
    writer.raw(track.frozen_sample_rate.to_string().as_bytes());
    writer.raw(b",\"frozen_path\":\"");
    writer.text(frozen_path);
    writer.raw(b"\",\"volume_automation\":");
    if !write_automation_points(writer, volume_automation) {
        return false;
    }
    writer.raw(b",\"pan_automation\":");
    if !write_automation_points(writer, pan_automation) {
        return false;
    }
    writer.raw(b",\"track_delay_automation\":");
    if !write_automation_points(writer, delay_automation) {
        return false;
    }
    writer.raw(b",\"expression_map\":");
    writer.raw(expression_map);
    writer.raw(b",\"expression_map_pro\":");
    writer.raw(expression_map_pro);
    writer.raw(b",\"plugin_automation\":[");
    for (lane_index, lane) in lanes.iter().enumerate() {
        if writer.cancelled() {
            return false;
        }
        if lane_index > 0 {
            writer.raw(b",");
        }
        let points = match unsafe { optional_slice(lane.points, lane.point_count) } {
            Some(points) => points,
            None => return false,
        };
        writer.raw(b"{\"plugin_index\":");
        writer.raw(lane.plugin_index.to_string().as_bytes());
        writer.raw(b",\"parameter_id\":");
        writer.raw(lane.parameter_id.to_string().as_bytes());
        writer.raw(b",\"points\":[");
        for (point_index, point) in points.iter().enumerate() {
            if writer.cancelled() {
                return false;
            }
            if point_index > 0 {
                writer.raw(b",");
            }
            writer.raw(b"{\"sample\":");
            writer.raw((point.time as u64).to_string().as_bytes());
            writer.raw(b",\"normalized\":");
            writer.number32(point.value);
            writer.raw(b",\"curve\":");
            writer.number32(point.curve);
            writer.raw(b"}");
        }
        writer.raw(b"]}");
    }
    writer.raw(b"],\"plugin_types\":[");
    for (index, plugin_type) in plugin_types.iter().enumerate() {
        if index > 0 {
            writer.raw(b",");
        }
        writer.raw(plugin_type.to_string().as_bytes());
    }
    writer.raw(b"],\"plugin_bypass\":[");
    for (index, value) in bypass.iter().enumerate() {
        if index > 0 {
            writer.raw(b",");
        }
        writer.boolean(*value != 0);
    }
    writer.raw(b"],\"plugin_parameter_values\":[");
    for (plugin_index, block) in parameters.iter().enumerate() {
        if writer.cancelled() {
            return false;
        }
        if plugin_index > 0 {
            writer.raw(b",");
        }
        let values = match unsafe { optional_slice(block.values, block.count) } {
            Some(values) => values,
            None => return false,
        };
        writer.raw(b"[");
        for (index, value) in values.iter().enumerate() {
            if index > 0 {
                writer.raw(b",");
            }
            writer.parameter(*value);
        }
        writer.raw(b"]");
    }
    writer.raw(b"],\"plugin_state_sizes\":[");
    let padded_state_count = states.len().max(plugin_types.len());
    for index in 0..padded_state_count {
        if writer.cancelled() {
            return false;
        }
        if index > 0 {
            writer.raw(b",");
        }
        let size = match states.get(index) {
            Some(state) => state.count,
            None => std::mem::size_of::<f32>(),
        };
        writer.raw(size.to_string().as_bytes());
    }
    writer.raw(b"],\"plugin_state_hashes\":[");
    for index in 0..padded_state_count {
        if writer.cancelled() {
            return false;
        }
        if index > 0 {
            writer.raw(b",");
        }
        let hash = match states.get(index) {
            Some(state) => {
                let bytes = match unsafe { optional_slice(state.bytes, state.count) } {
                    Some(bytes) => bytes,
                    None => return false,
                };
                fnv1a(bytes)
            }
            None => match marker_value(parameters, index) {
                Some(value) => fnv1a(&value.to_ne_bytes()),
                None => return false,
            },
        };
        writer.raw(hash.to_string().as_bytes());
    }
    writer.raw(b"],\"plugin_state_hex\":[");
    for index in 0..padded_state_count {
        if writer.cancelled() {
            return false;
        }
        if index > 0 {
            writer.raw(b",");
        }
        writer.raw(b"\"");
        match states.get(index) {
            Some(state) => {
                let bytes = match unsafe { optional_slice(state.bytes, state.count) } {
                    Some(bytes) => bytes,
                    None => return false,
                };
                writer.hex(bytes);
            }
            None => match marker_value(parameters, index) {
                Some(value) => writer.hex(&value.to_ne_bytes()),
                None => return false,
            },
        }
        writer.raw(b"\"");
    }
    writer.raw(b"],\"plugin_gui_state_hex\":[");
    for index in 0..padded_state_count {
        if writer.cancelled() {
            return false;
        }
        if index > 0 {
            writer.raw(b",");
        }
        writer.raw(b"\"");
        if let Some(state) = gui_states.get(index) {
            let bytes = match unsafe { optional_slice(state.bytes, state.count) } {
                Some(bytes) => bytes,
                None => return false,
            };
            writer.hex(bytes);
        }
        writer.raw(b"\"");
    }
    writer.raw(b"],\"sandbox_plugin_paths\":[");
    for (index, path) in sandbox_paths.iter().enumerate() {
        if writer.cancelled() {
            return false;
        }
        if index > 0 {
            writer.raw(b",");
        }
        writer.raw(b"\"");
        let bytes = match unsafe { optional_slice(path.data, path.len) } {
            Some(bytes) => bytes,
            None => return false,
        };
        writer.text(bytes);
        writer.raw(b"\"");
    }
    writer.raw(b"],\"sandbox_plugin_state_hex\":[");
    for (index, state) in sandbox_states.iter().enumerate() {
        if writer.cancelled() {
            return false;
        }
        if index > 0 {
            writer.raw(b",");
        }
        let bytes = match unsafe { optional_slice(state.bytes, state.count) } {
            Some(bytes) => bytes,
            None => return false,
        };
        writer.raw(b"\"");
        writer.hex(bytes);
        writer.raw(b"\"");
    }
    writer.raw(b"],\"sidechain_routes\":[");
    let mut first_sidechain = true;
    let sidechain_routes = writer.sidechain_routes;
    for route in sidechain_routes
        .iter()
        .filter(|route| route.destination_id == track.id)
    {
        if writer.cancelled() {
            return false;
        }
        if !first_sidechain {
            writer.raw(b",");
        }
        first_sidechain = false;
        writer.raw(b"{\"source_id\":");
        writer.raw(route.source_id.to_string().as_bytes());
        writer.raw(b",\"destination_id\":");
        writer.raw(route.destination_id.to_string().as_bytes());
        writer.raw(b",\"plugin_index\":");
        writer.raw(route.plugin_index.to_string().as_bytes());
        writer.raw(b",\"tap_point\":");
        writer.raw(route.tap_point.to_string().as_bytes());
        writer.raw(b"}");
    }
    writer.raw(b"],\"feedback_routes\":[");
    let mut first_feedback = true;
    let feedback_routes = writer.feedback_routes;
    for route in feedback_routes
        .iter()
        .filter(|route| route.source_id == track.id)
    {
        if writer.cancelled() {
            return false;
        }
        if !first_feedback {
            writer.raw(b",");
        }
        first_feedback = false;
        writer.raw(b"{\"source_id\":");
        writer.raw(route.source_id.to_string().as_bytes());
        writer.raw(b",\"destination_id\":");
        writer.raw(route.destination_id.to_string().as_bytes());
        writer.raw(b",\"gain\":");
        writer.number32(route.gain);
        writer.raw(b"}");
    }
    writer.raw(b"],\"regions\":[");
    for (index, region) in regions.iter().enumerate() {
        if writer.cancelled() {
            return false;
        }
        if index > 0 {
            writer.raw(b",");
        }
        if !unsafe { write_region(writer, region) } {
            return false;
        }
    }
    writer.raw(b"]}");
    true
}

pub(crate) fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 1469598103934665603u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(1099511628211);
    }
    hash
}

impl<'a> LayoutWriter<'a> {
    pub(crate) fn snapshot(&mut self, snapshot: &HirariProjectLayoutSnapshot) -> bool {
        let tracks = match unsafe { optional_slice(snapshot.tracks, snapshot.track_count) } {
            Some(tracks) => tracks,
            None => return false,
        };
        let routes = match unsafe {
            optional_slice(snapshot.sidechain_routes, snapshot.sidechain_route_count)
        } {
            Some(routes) => routes,
            None => return false,
        };
        let feedback = match unsafe {
            optional_slice(snapshot.feedback_routes, snapshot.feedback_route_count)
        } {
            Some(feedback) => feedback,
            None => return false,
        };
        self.sidechain_routes = routes;
        self.feedback_routes = feedback;
        self.raw(b"[");
        let mut serialized = 0usize;
        for track in tracks {
            if self.cancelled() {
                return false;
            }
            // The bootstrap track is a placeholder when a real project has
            // replaced it; it was never part of the saved layout.
            let is_empty_bootstrap = track.id == 0
                && unsafe { string_bytes(&track.name) } == Some(b"Audio 1".as_slice())
                && track.plugin_type_count == 0
                && track.region_count == 0
                && tracks.len() > 1;
            if is_empty_bootstrap {
                continue;
            }
            if serialized > 0 {
                self.raw(b",");
            }
            serialized += 1;
            if !unsafe { write_track(self, track) } {
                return false;
            }
        }
        self.raw(b"]");
        true
    }
}
