    #[test]
    fn score_pdf_systems_per_page_and_last_system_layout_settings() {
        let saved = notation_view_snapshot();
        let saved_override = NOTATION_PDF_SYSTEMS_OVERRIDE.with(|cell| cell.get());
        NOTATION_VIEW.with(|cell| {
            let mut view = cell.borrow_mut();
            view.pdf_systems_per_page = 0;
            view.pdf_justify_last = false;
        });
        notation_pdf_systems_set_override(0);
        assert_eq!(notation_pdf_systems_per_page((842, 595)), 2);
        assert_eq!(notation_pdf_systems_per_page((595, 842)), 3);
        assert_eq!(notation_pdf_systems_label(0), "AUTO");
        // Cycle AUTO -> 2 -> 3 -> 4 -> AUTO.
        assert_eq!(notation_view_cycle_pdf_systems(), 2);
        assert_eq!(notation_pdf_systems_label(2), "2/PG");
        assert_eq!(notation_view_cycle_pdf_systems(), 3);
        assert_eq!(notation_pdf_systems_label(3), "3/PG");
        assert_eq!(notation_view_cycle_pdf_systems(), 4);
        assert_eq!(notation_pdf_systems_label(4), "4/PG");
        assert_eq!(notation_view_cycle_pdf_systems(), 0);
        // Export guard forces slots and restores the previous override.
        {
            let _guard = NotationPdfSystemsGuard::enter(4);
            assert_eq!(notation_pdf_systems_per_page((842, 595)), 4);
            let aspect = 1600.0 / 520.0;
            let slots: Vec<_> = (0..4)
                .map(|slot| notation_pdf_system_slot((842, 595), aspect, slot))
                .collect();
            for (index, (x, y, w, h)) in slots.iter().enumerate() {
                assert!(*x >= 0.0 && *x + *w <= 842.0 + 1.0e-6, "slot {index} x/w");
                assert!(*y >= 0.0 && *y + *h <= 595.0 + 1.0e-6, "slot {index} y/h");
                if index > 0 {
                    let (_, prev_y, _, prev_h) = slots[index - 1];
                    assert!(
                        y + h <= prev_y + 1.0e-6,
                        "slots stack without overlap: {slots:?}"
                    );
                }
            }
        }
        assert_eq!(
            NOTATION_PDF_SYSTEMS_OVERRIDE.with(|cell| cell.get()),
            saved_override
        );
        assert_eq!(notation_pdf_systems_per_page((842, 595)), 2);
        // Justify-last toggle flips and reports its state.
        assert!(!notation_view_snapshot().pdf_justify_last);
        assert!(notation_view_toggle_pdf_justify_last());
        assert!(notation_view_snapshot().pdf_justify_last);
        assert!(!notation_view_toggle_pdf_justify_last());
        // Force override also validates out-of-range inputs back to AUTO.
        notation_pdf_systems_set_override(9);
        assert_eq!(notation_pdf_systems_per_page((595, 842)), 3);
        notation_pdf_systems_set_override(3);
        assert_eq!(notation_pdf_systems_per_page((842, 595)), 3);
        notation_pdf_systems_set_override(saved_override);
        NOTATION_VIEW.with(|cell| *cell.borrow_mut() = saved);
    }
