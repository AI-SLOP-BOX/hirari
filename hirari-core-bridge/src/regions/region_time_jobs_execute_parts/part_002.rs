

pub(in crate::region_time_jobs) fn align_finalize(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> bool {
    let Some(job) = lookup_job(alignment_registry(), host, region_key(track_id, region_id)) else {
        return false;
    };
    finalize_common(&job, ops, host, b"Align Audio Regions to Reference\0", true)
}

pub(in crate::region_time_jobs) fn quantize_finalize(
    ops: &HirariRegionHostOps,
    host: *mut c_void,
    track_id: u32,
    region_id: u32,
) -> bool {
    let Some(job) = lookup_job(quantize_registry(), host, region_key(track_id, region_id)) else {
        return false;
    };
    if job.status() != STATUS_READY {
        return false;
    }
    // A tempo or sample-rate change pins the previous map to a timeline the
    // project no longer has; the user has to re-run the quantize.
    if undo_locked(ops, host) {
        return false;
    }
    let JobKind::Quantize {
        base_tempo,
        sample_rate,
        tempo_events,
        ..
    } = &job.kind
    else {
        return false;
    };
    let Some(tempo_state) = ops.tempo_state.map(|f| unsafe { f(host) }) else {
        return false;
    };
    let current_bpm = unsafe { hirari_tempo_map_get_current_bpm(tempo_state) } as f64;
    let current_rate = ops.sample_rate.map_or(f64::NAN, |f| unsafe { f(host) });
    let current_events = tempo_snapshot(tempo_state);
    if (current_bpm - base_tempo).abs() > 1.0e-9
        || (current_rate - sample_rate).abs() > 1.0e-9
        || current_events.len() != tempo_events.len()
        || !current_events
            .iter()
            .zip(tempo_events)
            .all(|(left, right)| {
                left.sample_pos == right.sample_pos
                    && left.bpm == right.bpm
                    && left.ramp == right.ramp
            })
    {
        job.status.store(STATUS_FAILED, Ordering::Release);
        return false;
    }
    finalize_common(
        &job,
        ops,
        host,
        b"Quantize Synchronized Audio Regions\0",
        false,
    )
}
