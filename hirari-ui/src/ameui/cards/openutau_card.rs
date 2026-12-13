//! View cards for the AmeUI shell.
use crate::ameui::*;
impl HirariAmeApp {
    pub(crate) fn openutau_card_view(&self) -> View {
        // OpenUtau vocal card (OpenUtau editor parity): score pick
        // + launch + render pick + import into a new Vocal track.
        let open_score_source = self.openutau_source.clone();
        let score_busy = dialog_slot_pending(&open_score_source);
        let score_save_dialog_open = self.save_dialog_open.clone();
        let open_score_button = ButtonView::new("OPEN USTX")
            .content(icons::centered_button_icon("open", 40, 36))
            .tooltip("Open vocal score")
            .action_id("openutau.open")
            .secondary()
            .disabled(score_busy)
            .on_press(move |_| {
                if score_save_dialog_open.get() || dialog_slot_pending(&open_score_source) {
                    return;
                }
                let dialog = ame_ui::platform::NativeFileDialog::new()
                    .add_filter("OpenUtau score", &["ustx", "ust"]);
                store_dialog_handle(&open_score_source, dialog.pick_file_handle());
            });
        let open_score_source = self.openutau_source_path.clone();
        let open_score_caption = self.openutau_caption.clone();
        let launch_openutau = ButtonView::new("LAUNCH OPENUTAU")
            .content(icons::centered_button_icon("vocal", 40, 36))
            .tooltip("Launch OpenUtau")
            .action_id("openutau.launch")
            .secondary()
            .on_press(move |_| {
                // Take semantics preserved from the old slot: launching
                // consumes the picked score path.
                let source = open_score_source.get();
                open_score_source.set(None);
                let Some(source) = source else {
                    open_score_caption.set("PICK A SCORE FIRST".to_owned());
                    return;
                };
                if let Err(error) =
                    hirari_core_bridge::openutau::validate_source(&source.to_string_lossy())
                {
                    open_score_caption.set(format!("INVALID SCORE · {error}"));
                    return;
                }
                let app = hirari_core_bridge::openutau::application_path();
                if !app.is_dir() {
                    open_score_caption.set(format!("OPENUTAU NOT FOUND · {}", app.display()));
                    return;
                }
                #[cfg(target_os = "macos")]
                {
                    match std::process::Command::new("open")
                        .arg("-a")
                        .arg(&app)
                        .arg(&source)
                        .spawn()
                    {
                        Ok(_) => {
                            open_score_caption.set(format!("OPENUTAU LAUNCHED · {}", app.display()))
                        }
                        Err(error) => {
                            open_score_caption.set(format!("OPENUTAU LAUNCH FAILED: {error}"))
                        }
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    open_score_caption.set(
                        "OPENUTAU AUTO-LAUNCH IS UNAVAILABLE ON THIS PLATFORM · PICK RENDER TO CONTINUE"
                            .into(),
                    );
                }
            });
        let open_render_source = self.openutau_render.clone();
        let render_busy = dialog_slot_pending(&open_render_source);
        let render_save_dialog_open = self.save_dialog_open.clone();
        let pick_render_button = ButtonView::new("PICK RENDER")
            .content(icons::centered_button_icon("folder", 40, 36))
            .tooltip("Choose vocal render")
            .action_id("openutau.pick_render")
            .secondary()
            .disabled(render_busy)
            .on_press(move |_| {
                if render_save_dialog_open.get() || dialog_slot_pending(&open_render_source) {
                    return;
                }
                let dialog = ame_ui::platform::NativeFileDialog::new()
                    .add_filter("Rendered vocal", &["wav", "aif", "aiff"]);
                store_dialog_handle(&open_render_source, dialog.pick_file_handle());
            });
        let import_source = self.openutau_source_path.clone();
        let import_render = self.openutau_render_path.clone();
        let import_pending = self.pending_openutau.clone();
        let import_caption = self.openutau_caption.clone();
        let import_button = ButtonView::new("IMPORT VOCAL")
            .content(icons::centered_button_icon("import", 40, 36))
            .tooltip("Import rendered vocal audio")
            .action_id("openutau.import")
            .primary()
            .on_press(move |_| {
                let (Some(source), Some(render)) = (import_source.get(), import_render.get())
                else {
                    import_caption.set("PICK BOTH A SCORE AND A RENDER FIRST".to_owned());
                    return;
                };
                *import_pending.borrow_mut() = Some((source, render));
                import_caption.set("VOCAL IMPORT QUEUED".to_owned());
            });
        // Tuning sliders — normalized 0..=1 matching the engine contract.
        let scoop_state = self.openutau_scoop.clone();
        let vibrato_state = self.openutau_vibrato.clone();
        let dynamics_state = self.openutau_dynamics.clone();
        let consonants_state = self.openutau_consonants.clone();
        let scoop_slider = SliderView::new(scoop_state.get(), 0.0, 1.0)
            .action_id("openutau.scoop")
            .on_change(move |value| {
                scoop_state.set(value.clamp(0.0, 1.0));
            });
        let vibrato_slider = SliderView::new(vibrato_state.get(), 0.0, 1.0)
            .action_id("openutau.vibrato")
            .on_change(move |value| {
                vibrato_state.set(value.clamp(0.0, 1.0));
            });
        let dynamics_slider = SliderView::new(dynamics_state.get(), 0.0, 1.0)
            .action_id("openutau.dynamics")
            .on_change(move |value| {
                dynamics_state.set(value.clamp(0.0, 1.0));
            });
        let consonants_slider = SliderView::new(consonants_state.get(), 0.0, 1.0)
            .action_id("openutau.consonants")
            .on_change(move |value| {
                consonants_state.set(value.clamp(0.0, 1.0));
            });
        let apply_core = self.core.clone();
        let apply_source = self.openutau_source_path.clone();
        let apply_render = self.openutau_render_path.clone();
        let apply_scoop = self.openutau_scoop.clone();
        let apply_vibrato = self.openutau_vibrato.clone();
        let apply_dynamics = self.openutau_dynamics.clone();
        let apply_consonants = self.openutau_consonants.clone();
        let apply_caption = self.openutau_caption.clone();
        let apply_button = ButtonView::new("APPLY TUNING")
            .content(icons::centered_button_icon("check", 40, 36))
            .tooltip("Apply vocal tuning")
            .action_id("openutau.apply_tuning")
            .primary()
            .on_press(move |_| {
                let Some(core) = &apply_core else { return };
                let (Some(source), Some(render)) = (apply_source.get(), apply_render.get()) else {
                    apply_caption.set("PICK BOTH A SCORE AND A RENDER FIRST".to_owned());
                    return;
                };
                match core.set_openutau_tuning(
                    &source.to_string_lossy(),
                    &render.to_string_lossy(),
                    apply_scoop.get(),
                    apply_vibrato.get(),
                    apply_dynamics.get(),
                    apply_consonants.get(),
                ) {
                    Ok(()) => apply_caption.set("VOCAL TUNING SAVED".to_owned()),
                    Err(error) => apply_caption.set(format!("TUNING FAILED: {error}")),
                }
            });
        let openutau_card = View::Card(vec![View::VStack(vec![
            View::HStack(vec![
                icon("vocal"),
                View::Text("VOCAL SCORE".to_owned()),
                open_score_button.into(),
                launch_openutau.into(),
                pick_render_button.into(),
                import_button.into(),
                View::Caption(self.openutau_caption.get()),
            ]),
            View::HStack(vec![
                View::Caption("SCOOP".to_owned()),
                View::from(scoop_slider).with_accessibility_name("OpenUTAU scoop"),
                View::Caption("VIBRATO".to_owned()),
                View::from(vibrato_slider).with_accessibility_name("OpenUTAU vibrato"),
                View::Caption("DYNAMICS".to_owned()),
                View::from(dynamics_slider).with_accessibility_name("OpenUTAU dynamics"),
                View::Caption("CONSONANTS".to_owned()),
                View::from(consonants_slider).with_accessibility_name("OpenUTAU consonants"),
                apply_button.into(),
            ]),
        ])]);

        openutau_card
    }
}
