(|| {

        if loaded {
            rows.push(View::Caption(format!(
                "{} · {frames} FRAMES · ROOT {root_name}",
                sample_name
            )));
            if layer_a_loaded && layer_b_loaded {
                rows.push(View::Caption(format!(
                    "LAYER B · {layer_b_name} · {layer_b_frames} FRAMES · ROOT {layer_b_root}"
                )));
            }
            let mut pads: Vec<View> = Vec::with_capacity(SAMPLER_PAD_OFFSETS.len());
            for (index, &offset) in SAMPLER_PAD_OFFSETS.iter().enumerate() {
                let pitch = root_pitch.saturating_add(offset).min(127);
                let label = sampler_note_name(pitch);
                let pad_core = self.core.clone();
                let pad_status = self.sampler_status.clone();
                let pad_label = label.clone();
                let button = ButtonView::new(label)
                    .action_id(format!("sampler.pad.{index}"))
                    .secondary()
                    .tooltip(format!("Trigger the sampler at {pad_label}"))
                    .on_press(move |_| {
                        let Some(core) = &pad_core else {
                            pad_status.set("SAMPLER UNAVAILABLE".to_owned());
                            return;
                        };
                        let response = core.sampler_trigger_note_json(pitch);
                        let parsed: serde_json::Value =
                            serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                        if parsed["ok"].as_bool().unwrap_or(false) {
                            pad_status.set(format!(
                                "SAMPLER NOTE {} · LAYER {}",
                                pad_label,
                                parsed["layer_name"].as_str().unwrap_or("A")
                            ));
                        } else {
                            let code = parsed["code"]
                                .as_str()
                                .unwrap_or("failed")
                                .to_ascii_uppercase();
                            pad_status.set(format!("SAMPLER: {code}"));
                        }
                    });
                pads.push(button.into());
            }
            rows.push(View::HStack(pads));
            rows.push(View::HStack(vec![
                root_down.into(),
                root_up.into(),
                env_button.into(),
            ]));
            rows.push(View::HStack(vec![
                loop_button.into(),
                round_robin_button.into(),
            ]));
            rows.push(View::HStack(vec![
                filter_button.into(),
                View::Text("CUT".to_owned()).font_size(10),
                View::from(cutoff_slider)
                    .frame(Some(150), Some(24))
                    .with_accessibility_name("Sampler filter cutoff"),
                View::Caption(sampler_filter_cutoff_label(cutoff_hz)),
            ]));
            rows.push(View::HStack(vec![
                View::Text("RES".to_owned()).font_size(10),
                View::from(resonance_slider)
                    .frame(Some(150), Some(24))
                    .with_accessibility_name("Sampler filter resonance"),
                View::Caption(format!("{:.0}%", resonance * 100.0)),
            ]));
            rows.push(View::HStack(vec![
                View::Text("START".to_owned()).font_size(10),
                View::from(start_slider)
                    .frame(Some(150), Some(24))
                    .with_accessibility_name("Sampler sample start"),
                View::Caption(format!("{:.0}%", sample_start * 100.0)),
            ]));
            rows.push(View::HStack(vec![
                View::Text("END".to_owned()).font_size(10),
                View::from(end_slider)
                    .frame(Some(150), Some(24))
                    .with_accessibility_name("Sampler sample end"),
                View::Caption(format!("{:.0}%", sample_end * 100.0)),
                reverse_button.into(),
            ]));
            rows.push(View::HStack(vec![
                View::Text("VEL".to_owned()).font_size(10),
                View::from(velocity_slider)
                    .frame(Some(150), Some(24))
                    .with_accessibility_name("Sampler pad velocity"),
                View::Caption(format!("{velocity}")),
            ]));
            rows.push(View::HStack(vec![
                velocity_split_button.into(),
                key_split_button.into(),
            ]));
            rows.push(View::HStack(vec![
                View::Text("GAIN".to_owned()).font_size(10),
                View::from(gain_slider)
                    .frame(Some(150), Some(24))
                    .with_accessibility_name("Sampler output gain"),
                View::Caption(format!("{:+.1} dB", gain_db)),
            ]));
            rows.push(View::HStack(vec![
                View::Text("TUNE".to_owned()).font_size(10),
                View::from(tune_slider)
                    .frame(Some(150), Some(24))
                    .with_accessibility_name("Sampler fine tune"),
                View::Caption(sampler_tune_label(tune_cents)),
            ]));
        } else {
            rows.push(View::Caption(
                "LOAD AN AUDIO REGION TO SAMPLE AND DETECT ITS ROOT PITCH".to_owned(),
            ));
        }
        rows.push(View::HStack(vec![
            load_button.into(),
            load_b_button.into(),
            clear_button.into(),
        ]));
        rows.push(View::Caption(self.sampler_status.get()));
        View::Card(vec![View::VStack(rows)])
    
})()
