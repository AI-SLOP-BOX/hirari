

#[test]
fn hitpoint_quantize_pulls_hitpoints_to_the_grid() {
    let _guard = TEST_LOCK.lock().unwrap();
    let fixture = Fixture::new(vec![track(
        1,
        vec![region(2, state(0, 8192, 0), pattern(8192, 512))],
    )]);
    let ops = fixture.ops;

    // Non-strictly-increasing hitpoints are refused up front.
    assert!(!quantize_with_hitpoints(
        &ops,
        fixture.host,
        1,
        2,
        1.0,
        0.25,
        0.0,
        vec![4_000, 4_000],
    ));
    assert_eq!(
        status_of(quantize_registry(), fixture.host, region_key(1, 2)),
        0
    );

    assert!(quantize_with_hitpoints(
        &ops,
        fixture.host,
        1,
        2,
        1.0,
        0.25,
        0.0,
        vec![4_000],
    ));
    assert_eq!(
        fixture.wait(quantize_registry(), region_key(1, 2)),
        STATUS_READY,
        "hitpoint quantize must reach READY, not fail on monotonicity"
    );
    assert!(quantize_finalize(&ops, fixture.host, 1, 2));

    let inner = fixture.inner();
    let markers = &inner.tracks[0].regions[0].markers;
    assert!(
        markers
            .iter()
            .any(|marker| { marker.source_sample == 4_000 && marker.timeline_sample != 4_000 }),
        "the hitpoint at 4000 must be pulled toward its grid line: {markers:?}"
    );
    assert_eq!(
        (
            markers.last().unwrap().source_sample,
            markers.last().unwrap().timeline_sample
        ),
        (8192, 8192),
        "the far endpoint must be forced"
    );
    assert!(
        markers.windows(2).all(|pair| {
            pair[1].source_sample > pair[0].source_sample
                && pair[1].timeline_sample > pair[0].timeline_sample
        }),
        "warp points must strictly increase in both coordinates: {markers:?}"
    );
}

#[test]
fn hitpoint_quantize_refuses_regions_with_existing_warp_markers() {
    let _guard = TEST_LOCK.lock().unwrap();
    let mut warped = region(2, state(0, 8192, 0), pattern(8192, 512));
    warped.markers = vec![HirariWarpMarker {
        source_sample: 100,
        timeline_sample: 100,
        ..Default::default()
    }];
    let fixture = Fixture::new(vec![track(1, vec![warped])]);

    assert!(!quantize_with_hitpoints(
        &fixture.ops,
        fixture.host,
        1,
        2,
        1.0,
        0.25,
        0.0,
        vec![4_000],
    ));
    assert_eq!(
        status_of(quantize_registry(), fixture.host, region_key(1, 2)),
        0
    );
    assert!(fixture.inner().applied.is_empty());
}

#[test]
fn group_quantize_phase_locks_the_target_to_the_reference_member() {
    let _guard = TEST_LOCK.lock().unwrap();
    let span = 8192usize;
    let shift = 13usize;
    let mut rng = 0x1234_5678u32;
    let mut reference = Vec::with_capacity(span);
    for index in 0..span {
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        let noise = (rng as f32 / u32::MAX as f32) * 2.0 - 1.0;
        let envelope = if (index / 512) % 2 == 0 { 0.2 } else { 0.8 };
        reference.push(noise * envelope);
    }
    let mut target = vec![0.0f32; span];
    target[shift..].copy_from_slice(&reference[..span - shift]);
    let fixture = Fixture::new(vec![
        track(1, vec![region(2, state(0, 8192, 7), reference)]),
        track(2, vec![region(3, state(0, 8192, 7), target)]),
    ]);
    let ops = fixture.ops;
    assert!(quantize_with(&ops, fixture.host, 1, 2, 1.0, 0.25, 0.0));
    assert_eq!(
        fixture.wait(quantize_registry(), region_key(1, 2)),
        STATUS_READY
    );
    assert!(quantize_finalize(&ops, fixture.host, 1, 2));

    let inner = fixture.inner();
    let reference_markers = inner
        .tracks
        .iter()
        .find(|track| track.id == 1)
        .and_then(|track| track.regions.iter().find(|region| region.id == 2))
        .map(|region| region.markers.clone())
        .expect("reference markers must be applied");
    let target_markers = inner
        .tracks
        .iter()
        .find(|track| track.id == 2)
        .and_then(|track| track.regions.iter().find(|region| region.id == 3))
        .map(|region| region.markers.clone())
        .expect("target markers must be applied");
    assert!(reference_markers.len() >= 3);
    assert_eq!(target_markers.len(), reference_markers.len());
    let mut checked = 0usize;
    for marker in &target_markers[1..target_markers.len() - 1] {
        let source = marker.source_sample as f64;
        if source < shift as f64 + 32.0 || source > span as f64 - 32.0 {
            continue;
        }
        let reference_position = unsafe {
            crate::region_warp::hirari_region_source_position_at(
                reference_markers.as_ptr(),
                reference_markers.len(),
                marker.timeline_sample,
                1.0,
                span as u64,
            )
        };
        checked += 1;
        assert!(
            (reference_position - (source - shift as f64)).abs() <= 2.0,
            "marker source {source} timeline {} maps reference to {reference_position}",
            marker.timeline_sample
        );
    }
    assert!(
        checked >= 1,
        "phase lock must refine an interior marker ({checked})"
    );
}
