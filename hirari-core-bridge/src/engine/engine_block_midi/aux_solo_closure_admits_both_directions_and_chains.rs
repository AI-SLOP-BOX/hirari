

#[cfg(test)]
mod aux_graph_tests {
    use super::*;

    fn binding(source: u32, plugin: u32, bus: u32, dest: u32) -> crate::project_contracts::AuxOutputBinding {
        crate::project_contracts::AuxOutputBinding {
            engine_key: 1,
            source_track_id: source,
            plugin_index: plugin,
            source_bus_index: bus,
            destination_track_id: dest,
            gain: 1.0,
        }
    }

    #[test]
    fn aux_solo_closure_admits_both_directions_and_chains() {
        let bindings = [binding(10, 0, 1, 20), binding(20, 0, 1, 30)];
        // Soloed source admits its aux destination, and the chain
        // beyond it (fixpoint), but nothing unrelated.
        assert!(aux_edge_admits_track(&bindings, 20, true, &[10], false, 0));
        assert!(aux_edge_admits_track(&bindings, 30, true, &[10], false, 0));
        // Soloed destination admits its bound source (upstream
        // contributor precedent).
        assert!(aux_edge_admits_track(&bindings, 10, true, &[20], false, 0));
        assert!(aux_edge_admits_track(&bindings, 10, true, &[30], false, 0));
        // No solo anywhere admits nothing extra.
        assert!(!aux_edge_admits_track(&bindings, 20, false, &[], false, 0));
        assert!(!aux_edge_admits_track(&bindings, 99, true, &[10], false, 0));
        // An empty solo set never reaches this helper (kernel admits
        // all), and the helper stays closed.
        assert!(!aux_edge_admits_track(&bindings, 20, true, &[], false, 0));
    }

    #[test]
    fn aux_offline_target_admits_only_the_bound_source() {
        let bindings = [binding(10, 0, 1, 20), binding(10, 0, 2, 21)];
        assert!(aux_edge_admits_track(&bindings, 10, false, &[], true, 20));
        assert!(aux_edge_admits_track(&bindings, 10, false, &[], true, 21));
        // Rendering the source stem must not admit its aux returns.
        assert!(!aux_edge_admits_track(&bindings, 20, false, &[], true, 10));
        // Unrelated targets admit nothing.
        assert!(!aux_edge_admits_track(&bindings, 10, false, &[], true, 99));
    }

    #[test]
    fn aux_order_fix_moves_destinations_after_sources() {
        let bindings = [binding(10, 0, 1, 20), binding(20, 0, 1, 30)];
        let mut order = [30_u32, 99, 20, 10];
        ensure_aux_process_order(&mut order, &bindings);
        let position = |id: u32| order.iter().position(|&x| x == id).unwrap();
        assert!(position(10) < position(20), "source before aux: {order:?}");
        assert!(position(20) < position(30), "chained aux last: {order:?}");
        assert_eq!(order.len(), 4, "order fix never drops a track");

        // Already-ordered and absent-track bindings are no-ops.
        let mut ordered = [10_u32, 20, 30];
        ensure_aux_process_order(&mut ordered, &bindings);
        assert_eq!(ordered, [10, 20, 30]);
        let absent = [binding(777, 0, 1, 888)];
        ensure_aux_process_order(&mut ordered, &absent);
        assert_eq!(ordered, [10, 20, 30]);
    }

    #[test]
    fn aux_plane_sum_applies_gain_and_sanitizes_non_finite() {
        let mut dest_left = [0.5f32, 0.0, 1.0];
        let mut dest_right = [0.0f32, -0.5, 0.25];
        sum_aux_plane_into(
            &mut dest_left,
            &mut dest_right,
            &[0.25, f32::NAN, f32::INFINITY],
            &[-0.25, 0.125, f32::NEG_INFINITY],
            2.0,
        );
        assert_eq!(dest_left, [1.0, 0.0, 1.0], "non-finite contributes silence");
        assert_eq!(dest_right, [-0.5, -0.25, 0.25]);
        // A non-finite gain (registry refuses these; belt and braces)
        // sums nothing.
        sum_aux_plane_into(&mut dest_left, &mut dest_right, &[1.0; 3], &[1.0; 3], f32::NAN);
        assert_eq!(dest_left, [1.0, 0.0, 1.0]);
        // Length mismatch sums only the common window.
        sum_aux_plane_into(&mut dest_left[..1], &mut dest_right[..1], &[1.0; 3], &[1.0; 3], 1.0);
        assert_eq!(dest_left, [2.0, 0.0, 1.0]);
    }
}
