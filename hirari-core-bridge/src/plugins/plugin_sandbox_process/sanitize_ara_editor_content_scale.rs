use super::*;

/// Sanitizes a host-published editor content scale for the v14
/// mailbox bits: only finite values in `0.25..=8.0` are accepted
/// (returned unchanged); anything else — non-finite, non-positive,
/// or out of range — is rejected so the caller keeps the previously
/// published scale (0 bits = unknown on a fresh cache). Values are
/// never clamped into range: an out-of-range report is a caller bug
/// or a transient window-system reading, and silently publishing a
/// different scale than the window has would mislead scale-aware
/// views.
pub(in crate::plugin_sandbox_host) fn sanitize_ara_editor_content_scale(scale: f32) -> Option<f32> {
    if scale.is_finite() && (0.25..=8.0).contains(&scale) {
        Some(scale)
    } else {
        None
    }
}

/// Whether ARA session source metadata may be cached and seeded into a
/// worker mailbox: a non-empty source at a shared-range rate
/// (`dsp_limits`, the range the ARA protocol bind admits) with the
/// mono/stereo channel count the L/R window publisher carries (the
/// publish-window entrance and the session caller both refuse more
/// than 2). The cache is re-seeded into every fresh mapping, so a
/// request outside this range must be refused here rather than
/// cached for every later worker start to bind against.
pub(in crate::plugin_sandbox_host) fn ara_session_metadata_valid(
    sample_count: u64,
    sample_rate: f64,
    channels: u32,
) -> bool {
    sample_count > 0
        && (1..=2).contains(&channels)
        && crate::dsp_limits::is_supported_sample_rate(sample_rate)
}include!("remember_parameter.rs");
include!("ara_editor_size_state.rs");


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_content_scale_sanitization_accepts_only_the_finite_window() {
        // Boundaries are inclusive: 0.25x (quarter-density) through
        // 8x (extreme HiDPI) publish unchanged.
        assert_eq!(sanitize_ara_editor_content_scale(0.25), Some(0.25));
        assert_eq!(sanitize_ara_editor_content_scale(1.0), Some(1.0));
        assert_eq!(sanitize_ara_editor_content_scale(1.5), Some(1.5));
        assert_eq!(sanitize_ara_editor_content_scale(2.0), Some(2.0));
        assert_eq!(sanitize_ara_editor_content_scale(8.0), Some(8.0));
        // Outside the window the value is IGNORED, never clamped into
        // range: a misreported scale must not publish a fabricated one.
        assert_eq!(sanitize_ara_editor_content_scale(0.0), None);
        assert_eq!(sanitize_ara_editor_content_scale(0.24), None);
        assert_eq!(sanitize_ara_editor_content_scale(-1.0), None);
        assert_eq!(sanitize_ara_editor_content_scale(8.01), None);
        assert_eq!(sanitize_ara_editor_content_scale(100.0), None);
        // Non-finite garbage (uninitialized window-system reads) too.
        assert_eq!(sanitize_ara_editor_content_scale(f32::NAN), None);
        assert_eq!(sanitize_ara_editor_content_scale(f32::INFINITY), None);
        assert_eq!(sanitize_ara_editor_content_scale(f32::NEG_INFINITY), None);
    }

    #[test]
    fn editor_content_scale_setter_keeps_the_previous_value_on_reject() {
        let host = new_sandbox_host("builtin://passthrough", 48_000.0, 512, 2, "auto");
        assert_eq!(host.set_ara_editor_content_scale(2.0), Some(2.0));
        // A rejected update leaves the cached bits untouched, so the
        // next worker start still seeds the last good scale.
        assert_eq!(host.set_ara_editor_content_scale(f32::NAN), None);
        assert_eq!(host.set_ara_editor_content_scale(0.0), None);
        assert_eq!(host.set_ara_editor_content_scale(16.0), None);
        let cache = lock_control(&host.ara_session);
        assert_eq!(cache.editor_content_scale_bits, 2.0f32.to_bits());
    }

    #[test]
    fn ara_session_metadata_bounds_match_the_shared_ranges() {
        for (count, rate, channels) in [
            (1_u64, 8_000.0_f64, 1_u32),
            (240_000, 48_000.0, 2),
            (1, 384_000.0, 2),
        ] {
            assert!(
                ara_session_metadata_valid(count, rate, channels),
                "count {count} rate {rate} channels {channels} must be admitted"
            );
        }
        for (count, rate, channels) in [
            (0_u64, 48_000.0_f64, 2_u32),
            (240_000, 0.0, 2),
            (240_000, -1.0, 2),
            (240_000, 100.0, 2),
            (240_000, 7_999.9, 2),
            (240_000, 384_000.1, 2),
            (240_000, f64::NAN, 2),
            (240_000, f64::INFINITY, 2),
            (240_000, 48_000.0, 0),
            (240_000, 48_000.0, 3),
        ] {
            assert!(
                !ara_session_metadata_valid(count, rate, channels),
                "count {count} rate {rate} channels {channels} must be refused"
            );
        }
    }

    #[test]
    fn ara_session_setter_refuses_invalid_metadata_without_displacing_the_cache() {
        let host = new_sandbox_host("builtin://passthrough", 48_000.0, 512, 2, "auto");
        assert!(host.set_ara_session(true, 240_000, 48_000.0, 2));
        for (count, rate, channels) in [
            (0_u64, 48_000.0_f64, 2_u32),
            (240_000, 100.0, 2),
            (240_000, 384_000.1, 2),
            (240_000, f64::NAN, 2),
            (240_000, 48_000.0, 0),
            (240_000, 48_000.0, 3),
        ] {
            assert!(
                !host.set_ara_session(true, count, rate, channels),
                "count {count} rate {rate} channels {channels} must be refused"
            );
            assert!(
                !host.set_ara_session(false, count, rate, channels),
                "a disable carrying the same invalid metadata must be refused too"
            );
        }
        {
            let cache = lock_control(&host.ara_session);
            assert!(cache.enabled, "a refused request must not displace the cached session");
            assert_eq!(cache.sample_count, 240_000);
            assert_eq!(cache.sample_rate, 48_000.0);
            assert_eq!(cache.channels, 2);
        }
        // A valid request (including a disable) still records as before.
        assert!(host.set_ara_session(false, 240_000, 48_000.0, 2));
        let cache = lock_control(&host.ara_session);
        assert!(!cache.enabled);
        assert_eq!(cache.sample_count, 240_000);
        assert_eq!(cache.sample_rate, 48_000.0);
        assert_eq!(cache.channels, 2);
    }

    #[test]
    fn aux_output_bus_accessor_copies_only_staged_buses() {
        let host = new_sandbox_host("builtin://passthrough", 48_000.0, 512, 2, "auto");
        // No audio access held: count reads zero, copies refuse.
        let mut left = [7.0f32; 4];
        let mut right = [8.0f32; 4];
        assert_eq!(host.aux_output_bus_count(), 0);
        assert!(!host.copy_aux_output_bus(0, &mut left, &mut right));
        assert_eq!(left, [7.0; 4], "refused copy leaves buffers untouched");

        host.process_alive.store(true, Ordering::SeqCst);
        {
            let audio = host.audio_state_mut();
            audio.aux_outputs[0].samples[0][..4].copy_from_slice(&[0.1, 0.2, 0.3, 0.4]);
            audio.aux_outputs[0].samples[1][..4].copy_from_slice(&[-0.1, -0.2, -0.3, -0.4]);
            audio.aux_output_count = 1;
        }
        assert_eq!(host.aux_output_bus_count(), 1);
        assert!(host.copy_aux_output_bus(0, &mut left, &mut right), "staged bus copies");
        assert_eq!(left, [0.1, 0.2, 0.3, 0.4]);
        assert_eq!(right, [-0.1, -0.2, -0.3, -0.4]);
        // Bus 1 was never staged: refused, buffers untouched. Bus
        // indices past the v15 cap refuse even if a corrupt count
        // claims more.
        assert!(!host.copy_aux_output_bus(1, &mut left, &mut right));
        assert_eq!(left, [0.1, 0.2, 0.3, 0.4]);
        host.audio_state_mut().aux_output_count = 99;
        assert_eq!(host.aux_output_bus_count(), MAX_AUX_OUTPUT_BUSES as u32);
        assert!(!host.copy_aux_output_bus(4, &mut left, &mut right));
        host.process_alive.store(false, Ordering::SeqCst);
    }

    #[cfg(unix)]
    #[test]
    fn editor_resize_ack_clears_dirty_only_and_keeps_the_requested_size() {
        let host = new_sandbox_host("builtin://passthrough", 48_000.0, 512, 2, "auto");
        // No live mailbox: nothing to ack.
        assert!(!host.ack_ara_editor_resize());
        {
            let mut control = lock_control(&host.control);
            assert!(host.create_shared_memory(&mut control));
            // SAFETY: create_shared_memory just mapped the block and
            // exclusively owns it before spawn.
            let block = unsafe { &*control.mapped };
            // Simulate the worker's resizeView writes (requested size
            // first, dirty flag last with Release — see the adapter).
            block
                .ara_editor_requested_width
                .store(640, Ordering::Relaxed);
            block
                .ara_editor_requested_height
                .store(480, Ordering::Relaxed);
            block
                .ara_editor_resize_requested
                .store(1, Ordering::Release);
            // The mailbox accessors require a live worker; the mapping
            // is the same one a running worker would share.
            host.process_alive.store(true, Ordering::SeqCst);
            assert!(host.ack_ara_editor_resize());
            assert_eq!(block.ara_editor_resize_requested.load(Ordering::Acquire), 0);
            // The requested size survives the ack as last-known state.
            assert_eq!(
                block.ara_editor_requested_width.load(Ordering::Acquire),
                640
            );
            assert_eq!(
                block.ara_editor_requested_height.load(Ordering::Acquire),
                480
            );
            let (_, _, requested_w, requested_h, _, dirty) = host.ara_editor_size_state();
            assert_eq!((requested_w, requested_h), (640, 480));
            assert!(!dirty);
            host.process_alive.store(false, Ordering::SeqCst);
            host.release_shared(&mut control);
        }
    }
}
