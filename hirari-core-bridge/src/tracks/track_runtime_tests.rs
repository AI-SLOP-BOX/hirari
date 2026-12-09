//! Tests split out of track_runtime.rs.

    use super::*;

    #[test]
    fn a_null_runtime_refuses_every_entry() {
        unsafe {
            assert!(!hirari_track_process_block(ptr::null_mut(), ptr::null_mut(), 8, 0, 1));
            assert_eq!(hirari_track_runtime_transport_bpm(ptr::null_mut()), 120.0);
            assert_eq!(hirari_track_runtime_eq(ptr::null_mut(), 0), 1.0);
            assert_eq!(hirari_track_runtime_pdc_requested(ptr::null_mut()), 0);
            assert!(!hirari_track_runtime_is_muted(ptr::null_mut()));
            assert!(!hirari_track_runtime_is_deactivated(ptr::null_mut()));
            hirari_track_runtime_set_deactivated(ptr::null_mut(), 1);
            assert!(!hirari_track_runtime_is_deactivated(ptr::null_mut()));
            assert!(!hirari_track_runtime_set_input_monitor_mode(ptr::null_mut(), 1));
            assert_eq!(
                hirari_track_runtime_input_monitor_mode(ptr::null_mut()),
                INPUT_MONITOR_AUTO
            );
            hirari_track_runtime_destroy(ptr::null_mut());
            hirari_track_runtime_reset_for_offline_render(ptr::null_mut());
        }
    }

    #[test]
    fn input_monitor_mode_only_accepts_auto_in_and_off() {
        unsafe {
            let state = hirari_track_runtime_create(
                7,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            );
            assert!(!state.is_null());
            // A fresh runtime starts in Auto.
            assert_eq!(
                hirari_track_runtime_input_monitor_mode(state),
                INPUT_MONITOR_AUTO
            );
            assert!(hirari_track_runtime_set_input_monitor_mode(state, INPUT_MONITOR_IN));
            assert_eq!(
                hirari_track_runtime_input_monitor_mode(state),
                INPUT_MONITOR_IN
            );
            // Out-of-range modes are refused and leave the stored mode.
            assert!(!hirari_track_runtime_set_input_monitor_mode(state, 3));
            assert!(!hirari_track_runtime_set_input_monitor_mode(state, u32::MAX));
            assert_eq!(
                hirari_track_runtime_input_monitor_mode(state),
                INPUT_MONITOR_IN
            );
            assert!(hirari_track_runtime_set_input_monitor_mode(state, INPUT_MONITOR_OFF));
            assert_eq!(
                hirari_track_runtime_input_monitor_mode(state),
                INPUT_MONITOR_OFF
            );
            hirari_track_runtime_destroy(state);
        }
    }

    #[test]
    fn deactivation_starts_off_and_round_trips() {
        unsafe {
            let state = hirari_track_runtime_create(
                7,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            );
            assert!(!state.is_null());
            // A fresh runtime is active.
            assert!(!hirari_track_runtime_is_deactivated(state));
            hirari_track_runtime_set_deactivated(state, 1);
            assert!(hirari_track_runtime_is_deactivated(state));
            // Any nonzero byte deactivates, exactly like the mute flag;
            // zero is the only reactivation.
            hirari_track_runtime_set_deactivated(state, 0);
            assert!(!hirari_track_runtime_is_deactivated(state));
            hirari_track_runtime_destroy(state);
        }
    }

    #[test]
    fn auto_monitoring_follows_arm_and_recording_only() {
        let audible = TrackRuntime::input_monitor_audible_at;
        // Auto: only armed or recording.
        assert!(!audible(INPUT_MONITOR_AUTO, false, false));
        assert!(audible(INPUT_MONITOR_AUTO, true, false));
        assert!(audible(INPUT_MONITOR_AUTO, false, true));
        assert!(audible(INPUT_MONITOR_AUTO, true, true));
        // In: always, whatever the arm/record state.
        assert!(audible(INPUT_MONITOR_IN, false, false));
        assert!(audible(INPUT_MONITOR_IN, true, true));
        // Off: never, even armed while recording.
        assert!(!audible(INPUT_MONITOR_OFF, false, false));
        assert!(!audible(INPUT_MONITOR_OFF, true, true));
        // A corrupted mode reads as Auto, never as always-on.
        assert!(!audible(99, false, false));
        assert!(audible(99, true, false));
    }
