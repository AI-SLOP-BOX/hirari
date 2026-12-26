

#[cfg(test)]
mod tests {
    use super::{CompSegment, CompingOrchestrator, ScoredTake, Take, TakeRegion};

    fn orchestrator() -> CompingOrchestrator {
        let mut comp = CompingOrchestrator::new();
        comp.add_take(Take {
            id: 1,
            name: "Take 1".into(),
            start_sample: 0,
            end_sample: 1000,
            regions: Vec::new(),
            lane: false,
        });
        comp.add_take(Take {
            id: 2,
            name: "Take 2".into(),
            start_sample: 0,
            end_sample: 1000,
            regions: Vec::new(),
            lane: false,
        });
        comp
    }

    #[test]
    fn accepts_non_overlapping_segments_and_resolves_fade() {
        let mut comp = orchestrator();
        comp.set_segments(vec![
            CompSegment {
                take_id: 1,
                start: 0,
                len: 500,
                crossfade_samples: 32,
            },
            CompSegment {
                take_id: 2,
                start: 500,
                len: 500,
                crossfade_samples: 32,
            },
        ]);
        assert!(comp.audit_comping());
        assert_eq!(comp.resolve_active_take_at(510), (2, 32));
    }

    #[test]
    fn rejects_overlaps_unknown_takes_and_invalid_fades() {
        let mut comp = orchestrator();
        comp.set_segments(vec![
            CompSegment {
                take_id: 99,
                start: 0,
                len: 500,
                crossfade_samples: 32,
            },
            CompSegment {
                take_id: 1,
                start: 400,
                len: 500,
                crossfade_samples: 600,
            },
        ]);
        assert!(comp.current_comp.is_empty());
        assert!(comp.audit_comping());
    }

    #[test]
    fn empty_comp_and_out_of_range_positions_resolve_to_no_take() {
        let mut comp = orchestrator();
        assert_eq!(comp.resolve_active_take_at(0), (0, 0));
        assert_eq!(comp.resolve_active_take_at(u64::MAX), (0, 0));

        comp.set_segments(vec![CompSegment {
            take_id: 1,
            start: 100,
            len: 50,
            crossfade_samples: 8,
        }]);
        assert_eq!(comp.resolve_active_take_at(99), (0, 0));
        assert_eq!(comp.resolve_active_take_at(100), (1, 8));
        assert_eq!(comp.resolve_active_take_at(149), (1, 0));
        assert_eq!(comp.resolve_active_take_at(150), (0, 0));
    }

    #[test]
    fn comp_lane_take_replacement_and_removal_are_safe() {
        let mut comp = orchestrator();
        comp.set_segments(vec![CompSegment {
            take_id: 1,
            start: 0,
            len: 500,
            crossfade_samples: 8,
        }]);
        assert!(comp.replace_segment_take(0, 500, 2));
        assert_eq!(comp.current_comp[0].take_id, 2);
        assert!(!comp.replace_segment_take(0, 500, 99));
        assert!(comp.remove_take(2));
        assert!(comp.current_comp.is_empty());
        assert!(comp.audit_comping());
    }

    #[test]
    fn swipe_replaces_overlap_and_preserves_both_neighbor_fragments() {
        let mut comp = orchestrator();
        comp.set_segments(vec![CompSegment {
            take_id: 1,
            start: 100,
            len: 700,
            crossfade_samples: 12,
        }]);
        assert!(comp.swipe_take_region(2, 300, 500, 64));
        assert_eq!(
            comp.current_comp,
            vec![
                CompSegment {
                    take_id: 1,
                    start: 100,
                    len: 200,
                    crossfade_samples: 64,
                },
                CompSegment {
                    take_id: 2,
                    start: 300,
                    len: 200,
                    crossfade_samples: 64,
                },
                CompSegment {
                    take_id: 1,
                    start: 500,
                    len: 300,
                    crossfade_samples: 64,
                },
            ]
        );
        assert!(comp.audit_comping());
        assert!(!comp.swipe_take_region(99, 700, 800, 8));
        assert!(!comp.swipe_take_region(2, 900, 1100, 8));
        assert_eq!(comp.current_comp[1].take_id, 2);
    }

    fn scored(take_id: u32, score: f32) -> ScoredTake {
        ScoredTake { take_id, score }
    }

    #[test]
    fn lane_take_with_zero_region_id_is_refused_by_add_take_and_audit() {
        // `region_id == 0` is the track-scoped MIDI lane sentinel, not
        // a native region: `add_take` refuses to insert such a take,
        // and a directly-built one fails the audit every restore and
        // save path gates on. This pins the registry half of the MIDI
        // comp blocker map (see the module docs).
        let mut comp = CompingOrchestrator::new();
        comp.add_take(Take {
            id: 1,
            name: "MIDI Lane Pass".into(),
            start_sample: 0,
            end_sample: 1000,
            regions: vec![TakeRegion {
                track_id: 7,
                region_id: 0,
            }],
            lane: false,
        });
        assert!(comp.takes.is_empty(), "lane take must not be inserted");

        let unaudited = CompingOrchestrator {
            takes: vec![Take {
                id: 1,
                name: "MIDI Lane Pass".into(),
                start_sample: 0,
                end_sample: 1000,
                regions: vec![TakeRegion {
                    track_id: 7,
                    region_id: 0,
                }],
                lane: false,
            }],
            current_comp: Vec::new(),
        };
        assert!(!unaudited.audit_comping());

        // Batch 420 lane form: `lane: true` with exactly one
        // track-lane binding inserts and audits clean; every other
        // lane shape is refused by both gates.
        let lane_take = |id: u32, regions: Vec<TakeRegion>| Take {
            id,
            name: format!("MIDI Lane Pass {id}"),
            start_sample: 0,
            end_sample: 1000,
            regions,
            lane: true,
        };
        let mut comp = CompingOrchestrator::new();
        comp.add_take(lane_take(
            1,
            vec![TakeRegion {
                track_id: 7,
                region_id: 0,
            }],
        ));
        assert_eq!(comp.takes.len(), 1, "lane form must insert");
        assert!(comp.audit_comping(), "lane form must audit clean");
        for bad in [
            // Lane=true but a native region instead of the lane binding.
            lane_take(2, vec![TakeRegion { track_id: 7, region_id: 9 }]),
            // Lane=true with two bindings.
            lane_take(
                3,
                vec![
                    TakeRegion { track_id: 7, region_id: 0 },
                    TakeRegion { track_id: 8, region_id: 0 },
                ],
            ),
            // Lane=true with no binding at all.
            lane_take(4, Vec::new()),
            // Lane=true binding a zero track.
            lane_take(5, vec![TakeRegion { track_id: 0, region_id: 0 }]),
        ] {
            let mut probe = CompingOrchestrator::new();
            let id = bad.id;
            probe.add_take(bad.clone());
            assert!(probe.takes.is_empty(), "bad lane shape {id} must be refused");
            let unaudited = CompingOrchestrator {
                takes: vec![bad],
                current_comp: Vec::new(),
            };
            assert!(!unaudited.audit_comping(), "bad lane shape {id} must fail audit");
        }
        // Serde round-trip: lane flag survives only when true
        // (false stays byte-identical to the pre-lane shape).
        let lane_json = serde_json::to_string(&comp.takes[0]).unwrap();
        assert!(lane_json.contains("\"lane\":true"), "{lane_json}");
        let back: Take = serde_json::from_str(&lane_json).unwrap();
        assert_eq!(back, comp.takes[0]);
        let audio = Take {
            id: 9,
            name: "Audio".into(),
            start_sample: 0,
            end_sample: 10,
            regions: Vec::new(),
            lane: false,
        };
        assert!(
            !serde_json::to_string(&audio).unwrap().contains("lane"),
            "audio takes serialize exactly as before (byte-stable)"
        );
    }

    #[test]
    fn regionless_takes_audit_clean_and_segments_resolve() {
        // The segment half of the registry is take-source agnostic:
        // regionless takes with full-range segments audit clean and
        // swipe/resolve work. What is missing for MIDI is a playback
        // consumer for `resolve_active_take_at` over notes (and a
        // lane-take form above), not segment storage.
        let mut comp = CompingOrchestrator::new();
        comp.add_take(Take {
            id: 1,
            name: "Pass 1".into(),
            start_sample: 0,
            end_sample: 1000,
            regions: Vec::new(),
            lane: false,
        });
        comp.add_take(Take {
            id: 2,
            name: "Pass 2".into(),
            start_sample: 0,
            end_sample: 1000,
            regions: Vec::new(),
            lane: false,
        });
        comp.set_segments(vec![CompSegment {
            take_id: 1,
            start: 0,
            len: 1000,
            crossfade_samples: 0,
        }]);
        assert!(comp.audit_comping());
        assert_eq!(comp.resolve_active_take_at(999), (1, 0));
        assert!(comp.swipe_take_region(2, 400, 600, 0));
        assert_eq!(comp.resolve_active_take_at(500), (2, 0));
        assert_eq!(comp.resolve_active_take_at(100), (1, 0));
        assert!(comp.audit_comping());
    }

    #[test]
    fn auto_comp_picks_highest_score_and_tie_returns_last_listed() {
        let mut comp = orchestrator();
        // One scalar score per take: the same winner owns every window.
        assert!(comp.auto_comp(0, 1000, 500, &[scored(1, 2.0), scored(2, 1.0)], 0));
        assert_eq!(
            comp.current_comp,
            vec![
                CompSegment {
                    take_id: 1,
                    start: 0,
                    len: 500,
                    crossfade_samples: 0,
                },
                CompSegment {
                    take_id: 1,
                    start: 500,
                    len: 500,
                    crossfade_samples: 0,
                },
            ]
        );
        // Equal scores: max_by returns the last maximal entry in the slice,
        // so slice order decides ties (finalize passes pass order, hence a
        // tie picks the last pass, matching the legacy last-take choice).
        assert!(comp.auto_comp(0, 1000, 1000, &[scored(1, 1.0), scored(2, 1.0)], 0));
        assert_eq!(comp.current_comp[0].take_id, 2);
        assert!(comp.auto_comp(0, 1000, 1000, &[scored(2, 1.0), scored(1, 1.0)], 0));
        assert_eq!(comp.current_comp[0].take_id, 1);
    }

    #[test]
    fn auto_comp_window_picks_score_each_window_and_coalesce() {
        let comp = orchestrator();
        let picks = comp
            .auto_comp_window_picks(
                &[
                    (0, 400, vec![scored(1, 3.0), scored(2, 1.0)]),
                    (400, 700, vec![scored(1, 3.0), scored(2, 1.0)]),
                    (700, 1000, vec![scored(1, 0.0), scored(2, 2.0)]),
                ],
                0,
            )
            .expect("every window has a covering scored take");
        assert_eq!(
            picks,
            vec![
                CompSegment {
                    take_id: 1,
                    start: 0,
                    len: 700,
                    crossfade_samples: 0,
                },
                CompSegment {
                    take_id: 2,
                    start: 700,
                    len: 300,
                    crossfade_samples: 0,
                },
            ]
        );
        // The helper is pure: it never installs the picks by itself.
        assert!(comp.current_comp.is_empty());
    }

    #[test]
    fn auto_comp_failures_are_atomic_and_keep_the_existing_comp() {
        let mut comp = orchestrator();
        comp.set_segments(vec![CompSegment {
            take_id: 1,
            start: 0,
            len: 500,
            crossfade_samples: 0,
        }]);
        let before = comp.current_comp.clone();
        // Window extends past every take's end: no covering candidate.
        assert!(!comp.auto_comp(0, 1100, 1000, &[scored(1, 1.0), scored(2, 2.0)], 0));
        assert_eq!(comp.current_comp, before);
        // More scores than registered takes is rejected by auto_select_take.
        assert!(!comp.auto_comp(
            0,
            1000,
            1000,
            &[scored(1, 1.0), scored(2, 2.0), scored(1, 3.0)],
            0
        ));
        assert_eq!(comp.current_comp, before);
        // Crossfade larger than the window, empty window lists, and windows
        // without any finite covering score all refuse without mutation.
        assert!(!comp.auto_comp(0, 100, 100, &[scored(1, 1.0)], 101));
        assert_eq!(comp.auto_comp_window_picks(&[], 0), None);
        assert_eq!(
            comp.auto_comp_window_picks(&[(0, 100, vec![scored(1, f32::NAN)])], 0),
            None
        );
        assert_eq!(
            comp.auto_comp_window_picks(&[(0, 100, vec![scored(1, 1.0)])], 101),
            None
        );
        assert_eq!(comp.current_comp, before);
    }

    #[test]
    fn aggregate_caps_mirror_project_admission_and_refuse_overflow() {
        // Project document admission refuses more than
        // `MAX_PROJECT_COMP_TAKES` takes or `MAX_PROJECT_COMP_SEGMENTS`
        // segments, so building or auditing past either cap here would
        // strand a live comp no save could write back. Every mutation
        // path and the audit restore gates on must refuse at the cap.
        let max_takes = crate::project::MAX_PROJECT_COMP_TAKES;
        let max_segments = crate::project::MAX_PROJECT_COMP_SEGMENTS;
        let take = |id: u32| Take {
            id,
            name: format!("Take {id}"),
            start_sample: 0,
            end_sample: 1000,
            regions: Vec::new(),
            lane: false,
        };
        let segments = |count: usize, len: u64| {
            (0..count)
                .map(|index| CompSegment {
                    take_id: 1,
                    start: index as u64 * len,
                    len,
                    crossfade_samples: 0,
                })
                .collect::<Vec<_>>()
        };

        // Takes: a full table refuses one more (built directly so the
        // test does not pay add_take's duplicate scan per row), and an
        // oversized table fails the audit snapshot restore gates on.
        let mut comp = CompingOrchestrator {
            takes: (1..=max_takes as u32).map(|id| take(id)).collect(),
            current_comp: Vec::new(),
        };
        comp.add_take(take(max_takes as u32 + 1));
        assert_eq!(comp.takes.len(), max_takes, "add_take must refuse past the cap");
        comp.takes.push(take(max_takes as u32 + 1));
        assert!(!comp.audit_comping(), "oversized take table must fail audit");

        // Segments: set_segments refuses past the cap and keeps the
        // prior comp; the audit refuses an oversized table outright.
        let mut comp = CompingOrchestrator::new();
        comp.add_take(Take {
            id: 1,
            name: "Wide".into(),
            start_sample: 0,
            end_sample: (max_segments as u64 + 2) * 10,
            regions: Vec::new(),
            lane: false,
        });
        comp.set_segments(vec![CompSegment {
            take_id: 1,
            start: 0,
            len: 10,
            crossfade_samples: 0,
        }]);
        comp.set_segments(segments(max_segments + 1, 10));
        assert_eq!(comp.current_comp.len(), 1, "oversized set_segments must not install");
        let oversized = CompingOrchestrator {
            takes: comp.takes.clone(),
            current_comp: segments(max_segments + 1, 10),
        };
        assert!(!oversized.audit_comping(), "oversized segment table must fail audit");

        // At the cap exactly: the table audits clean, replacing an
        // existing interval still works, but growing it refuses, and a
        // swipe whose split fragments would exceed the cap refuses
        // without mutating.
        comp.current_comp = segments(max_segments, 10);
        assert!(comp.audit_comping(), "a table at the cap must audit clean");
        assert!(comp.add_segment(CompSegment {
            take_id: 1,
            start: 0,
            len: 10,
            crossfade_samples: 4,
        }));
        assert!(!comp.add_segment(CompSegment {
            take_id: 1,
            start: (max_segments as u64 + 1) * 10,
            len: 10,
            crossfade_samples: 0,
        }));
        assert_eq!(comp.current_comp.len(), max_segments);
        comp.add_take(Take {
            id: 2,
            name: "Wide 2".into(),
            start_sample: 0,
            end_sample: (max_segments as u64 + 2) * 10,
            regions: Vec::new(),
            lane: false,
        });
        let before = comp.current_comp.clone();
        assert!(!comp.swipe_take_region(2, 15, 25, 0));
        assert_eq!(comp.current_comp, before, "an overflowing swipe must not mutate");
    }
}

#[cfg(test)]
mod legacy_ffi_tests {
    use super::{
        hirari_comping_legacy_active_take_at, hirari_comping_legacy_add_take,
        hirari_comping_legacy_clear, hirari_comping_legacy_clone, hirari_comping_legacy_create,
        hirari_comping_legacy_destroy, hirari_comping_legacy_set_segment,
    };

    #[test]
    fn legacy_comping_api_keeps_sorted_segments_and_deep_clone_behavior() {
        unsafe {
            let state = hirari_comping_legacy_create();
            assert!(!state.is_null());
            assert!(hirari_comping_legacy_add_take(state, 1, 0, 1000));
            assert!(hirari_comping_legacy_add_take(state, 2, 0, 1000));
            assert!(hirari_comping_legacy_set_segment(state, 1, 200, 100));
            assert!(hirari_comping_legacy_set_segment(state, 1, 0, 100));
            assert_eq!(hirari_comping_legacy_active_take_at(state, 50), 1);
            assert_eq!(hirari_comping_legacy_active_take_at(state, 150), 0);
            assert!(hirari_comping_legacy_set_segment(state, 2, 0, 80));
            assert_eq!(hirari_comping_legacy_active_take_at(state, 50), 2);

            let cloned = hirari_comping_legacy_clone(state);
            assert!(!cloned.is_null());
            hirari_comping_legacy_clear(cloned);
            assert_eq!(hirari_comping_legacy_active_take_at(cloned, 50), 0);
            assert_eq!(hirari_comping_legacy_active_take_at(state, 50), 2);
            hirari_comping_legacy_destroy(cloned);
            hirari_comping_legacy_destroy(state);
        }
    }
}
