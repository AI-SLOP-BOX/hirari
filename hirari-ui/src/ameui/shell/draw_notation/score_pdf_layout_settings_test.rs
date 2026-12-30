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

    #[test]
    fn score_pdf_publication_title_and_page_numbers() {
        let rgba = [255u8, 0, 0, 255];
        let raster = score_pdf_bytes_systems_paper_with_title(
            &[vec![(1u32, 1u32, &rgba[..])], vec![(1u32, 1u32, &rgba[..])]],
            (842, 595),
            "My (Song)",
        )
        .expect("raster publication PDF");
        let rcontains = |needle: &[u8]| raster.windows(needle.len()).any(|w| w == needle);
        assert!(rcontains(b"/Font << /F1"));
        assert!(rcontains(b"/BaseFont /Helvetica"));
        assert!(rcontains(b"(My \\(Song\\))"), "escaped title");
        assert!(rcontains(b"(Page 1 / 2)"), "first page footer");
        assert!(rcontains(b"(Page 2 / 2)"), "last page footer");
        assert!(rcontains(b"/Title (My \\(Song\\))"), "info title");
        assert!(rcontains(b"/Kids [3 0 R 6 0 R]"), "page ids stay stable");

        let single = score_pdf_bytes_multi_paper_with_title(
            &[(1u32, 1u32, &rgba[..])],
            (595, 842),
            "Score Draft",
        )
        .expect("single-page publication PDF");
        let scontains = |needle: &[u8]| single.windows(needle.len()).any(|w| w == needle);
        assert!(scontains(b"/BaseFont /Helvetica"));
        assert!(scontains(b"(Score Draft)"));
        assert!(scontains(b"(Page 1 / 1)"));

        let mut scene = vello::Scene::new();
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(255, 0, 0, 255),
            None,
            &Rect::new(0.0, 0.0, 10.0, 20.0),
        );
        let vector = score_pdf_vector_bytes_paper_with_title(
            &scene,
            1280.0,
            520.0,
            (842, 595),
            "Vector (Score)",
        )
        .expect("vector publication PDF");
        let vcontains = |needle: &[u8]| vector.windows(needle.len()).any(|w| w == needle);
        assert!(vcontains(b"/BaseFont /Helvetica"));
        assert!(vcontains(b"(Vector \\(Score\\))"));
        assert!(vcontains(b"(Page 1 / 1)"));
        assert!(vcontains(b"1.0000 0.0000 0.0000 rg"));
    }

    #[test]
    fn score_pdf_publication_subtitle_and_composer_lines() {
        let rgba = [255u8, 0, 0, 255];
        let raster = score_pdf_bytes_systems_paper_with_publication(
            &[vec![(1u32, 1u32, &rgba[..])]],
            (842, 595),
            "Dawn Suite",
            "Op. 12",
            "A. Composer",
        )
        .expect("raster publication PDF");
        let rcontains = |needle: &[u8]| raster.windows(needle.len()).any(|w| w == needle);
        assert!(rcontains(b"(Dawn Suite)"), "title line");
        assert!(rcontains(b"(Op. 12)"), "subtitle line");
        assert!(rcontains(b"(A. Composer)"), "composer line");
        assert!(rcontains(b"/Author (A. Composer)"), "composer as PDF author");
        let single = score_pdf_bytes_multi_paper_with_publication(
            &[(1u32, 1u32, &rgba[..])],
            (595, 842),
            "Dawn Suite",
            "Op. 12",
            "A. Composer",
        )
        .expect("single-page publication PDF");
        let scontains = |needle: &[u8]| single.windows(needle.len()).any(|w| w == needle);
        assert!(scontains(b"(Dawn Suite)"));
        assert!(scontains(b"(Op. 12)"));
        assert!(scontains(b"(A. Composer)"));
        assert!(scontains(b"/Author (A. Composer)"));
        let with_subtitle = score_pdf_bytes_systems_paper_with_publication(
            &[vec![(1u32, 1u32, &rgba[..])], vec![(1u32, 1u32, &rgba[..])]],
            (842, 595),
            "Dawn Suite",
            "",
            "A. Composer",
        )
        .expect("two-page publication PDF");
        let tcontains = |needle: &[u8]| with_subtitle.windows(needle.len()).any(|w| w == needle);
        assert!(tcontains(b"(Dawn Suite)"));
        assert!(tcontains(b"(A. Composer)"));
        assert!(!tcontains(b"(Op. 12)"));
        let mut scene = vello::Scene::new();
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::from_rgba8(255, 0, 0, 255),
            None,
            &Rect::new(0.0, 0.0, 10.0, 20.0),
        );
        let vector = score_pdf_vector_bytes_paper_with_publication(
            &scene,
            1280.0,
            520.0,
            (842, 595),
            "Dawn Suite",
            "Op. 12",
            "A. Composer",
        )
        .expect("vector publication PDF");
        let vcontains = |needle: &[u8]| vector.windows(needle.len()).any(|w| w == needle);
        assert!(vcontains(b"(Dawn Suite)"));
        assert!(vcontains(b"(Op. 12)"));
        assert!(vcontains(b"(A. Composer)"));
        assert!(vcontains(b"/Author (A. Composer)"));
    }

    #[test]
    fn manual_system_breaks_reach_pdf_layout_break_beats() {
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        assert!(core.add_score_system_break(24.0));
        let breaks = app.notation_pdf_break_beats();
        assert!(breaks.iter().any(|beat| (*beat - 24.0).abs() < 1.0e-6));
        assert!(core.remove_score_system_break(24.0));
        let breaks = app.notation_pdf_break_beats();
        assert!(!breaks.iter().any(|beat| (*beat - 24.0).abs() < 1.0e-6));
    }

    #[test]
    fn manual_page_breaks_split_pdf_page_ranges() {
        // Six systems of 80 beats, 2 systems per page; a manual page break
        // at the third system's start fills page 1 early and respects the
        // remaining page capacity.
        let starts = [0.0, 80.0, 160.0, 240.0, 320.0, 400.0];
        let ranges = notation_pdf_page_ranges(&starts, &[], 2);
        assert_eq!(ranges, vec![(0, 2), (2, 4), (4, 6)]);
        let ranges = notation_pdf_page_ranges(&starts, &[80.0], 2);
        assert_eq!(ranges, vec![(0, 1), (1, 3), (3, 5), (5, 6)]);
        let ranges = notation_pdf_page_ranges(&starts, &[160.0], 2);
        assert_eq!(ranges, vec![(0, 2), (2, 4), (4, 6)]);
        let ranges = notation_pdf_page_ranges(&starts, &[0.0, 400.0], 4);
        assert_eq!(ranges, vec![(0, 4), (4, 5), (5, 6)]);
        assert_eq!(notation_pdf_page_ranges(&[], &[16.0], 2), Vec::new());
    }
