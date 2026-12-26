

#[no_mangle]
pub unsafe extern "C" fn hirari_routing_engine_process_track_fanout(
    state: *const c_void,
    source_id: u32,
    source_channels: *const *const f32,
    source_channel_count: u32,
    source_send_pre_left: *const f32,
    source_send_pre_right: *const f32,
    source_send_post_left: *const f32,
    source_send_post_right: *const f32,
    source_track_delay_samples: u32,
    destinations: *const crate::routing_fanout::RoutingTrackDestination,
    destination_count: usize,
    master_left: *mut f32,
    master_right: *mut f32,
    send_scratch_left: *mut f32,
    send_scratch_right: *mut f32,
    frames: u32,
    max_send_frames: u32,
    add_bus_pre_fx: Option<crate::routing_fanout::BusPreFxAdd>,
) {
    let Some(core) = (unsafe { engine(state) }) else {
        return;
    };
    unsafe {
        crate::routing_fanout::hirari_routing_process_track_fanout(
            core.gains,
            core.send_pdc,
            source_id,
            source_channels,
            source_channel_count,
            source_send_pre_left,
            source_send_pre_right,
            source_send_post_left,
            source_send_post_right,
            source_track_delay_samples,
            destinations,
            destination_count,
            master_left,
            master_right,
            send_scratch_left,
            send_scratch_right,
            frames,
            max_send_frames,
            add_bus_pre_fx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connections(state: *const c_void) -> Vec<RoutingConnectionRecord> {
        let mut count = 0usize;
        let records = unsafe { hirari_routing_engine_copy_connections(state, &mut count) };
        if records.is_null() {
            return Vec::new();
        }
        let copied = unsafe { std::slice::from_raw_parts(records, count) }
            .iter()
            .map(|record| RoutingConnectionRecord {
                source_id: record.source_id,
                destination_id: record.destination_id,
                gain: record.gain,
                send: record.send,
                pre_fader: record.pre_fader,
            })
            .collect();
        unsafe { hirari_routing_connection_array_free(records, count) };
        copied
    }

    #[test]
    fn engine_owns_the_graph_and_returns_removed_edges() {
        let state = hirari_routing_engine_create();
        assert!(!state.is_null());
        assert!(unsafe { hirari_routing_engine_add_connection(state, 1, 2, 0.5, false, false) });
        assert!(unsafe { hirari_routing_engine_add_connection(state, 1, 3, 0.25, true, true) });
        let taken = connections(state);
        assert_eq!(taken.len(), 2);
        assert!(unsafe { hirari_routing_engine_has_connection(state, 1, 2) });
        assert!((unsafe { hirari_routing_engine_send_gain(state, 1, 3) } - 0.25).abs() < 1.0e-6);

        let mut count = 0usize;
        let removed =
            unsafe { hirari_routing_engine_remove_connections_for_node(state, 1, &mut count) };
        assert!(!removed.is_null());
        unsafe { hirari_routing_connection_array_free(removed, count) };
        assert!(connections(state).is_empty());
        unsafe { hirari_routing_engine_destroy(state) };
    }

    #[test]
    fn feedback_edges_round_trip_and_reset_clears_every_store() {
        let state = hirari_routing_engine_create();
        assert!(unsafe { hirari_routing_engine_add_feedback(state, 4, 5, 0.5) });
        assert!((unsafe { hirari_routing_engine_feedback_gain(state, 4, 5) } - 0.5).abs() < 1.0e-6);
        let mut count = 0usize;
        let copied = unsafe { hirari_routing_engine_copy_feedback(state, &mut count) };
        assert_eq!(count, 1);
        assert!(!copied.is_null());
        unsafe { hirari_routing_feedback_array_free(copied, count) };

        unsafe { hirari_routing_engine_reset(state) };
        assert!((unsafe { hirari_routing_engine_feedback_gain(state, 4, 5) }) < 0.0);
        unsafe { hirari_routing_engine_destroy(state) };
    }

    #[test]
    fn degenerate_nodes_and_handles_do_nothing() {
        assert!(!unsafe {
            hirari_routing_engine_add_connection(std::ptr::null_mut(), 1, 2, 1.0, false, false)
        });
        assert!(!unsafe { hirari_routing_engine_has_connection(std::ptr::null(), 1, 2) });
        let state = hirari_routing_engine_create();
        let mut count = 0usize;
        let out = unsafe {
            hirari_routing_engine_remove_connections_for_node(state, MAX_NODES, &mut count)
        };
        assert!(out.is_null());
        assert_eq!(count, 0);
        unsafe { hirari_routing_engine_destroy(state) };
    }
}
