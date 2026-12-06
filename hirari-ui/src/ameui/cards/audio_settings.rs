//! View cards for the AmeUI shell.
use crate::ameui::*;
impl HirariAmeApp {
    pub(crate) fn audio_settings_view(&self) -> View {
        let sample_rate = self.sample_rate.get();
        // Audio settings (the audio settings parity): sample-rate and
        // buffer cyclers plus reconnect, read from the engine each poll.
        let audio_ready = self.audio_ready.get();
        let audio_devices = self.device_count.get();
        let audio_buffer = self.audio_buffer.get();
        let rate_core = self.core.clone();
        let rate_state = self.audio_buffer.clone();
        let rate_sample_rate = self.sample_rate.clone();
        let rate_status = self.status.clone();
        let jack_manages_device = cfg!(target_os = "linux") && audio_ready;
        let rate_button = ButtonView::new(format!("{:.1} kHz", sample_rate / 1000.0))
            .action_id("audio.sample_rate_cycle")
            .tooltip(if jack_manages_device {
                "Project rate follows the loaded session. JACK controls the device rate."
            } else {
                "Cycle the sample rate"
            })
            .secondary()
            .disabled(jack_manages_device)
            .on_press(move |_| {
                const RATES: [u32; 5] = [44_100, 48_000, 88_200, 96_000, 192_000];
                let Some(core) = &rate_core else { return };
                let current = rate_sample_rate.get() as u32;
                let next = RATES
                    .iter()
                    .copied()
                    .find(|rate| *rate > current)
                    .unwrap_or(RATES[0]);
                if core.apply_audio_config(next, rate_state.get()) {
                    rate_status.set(format!("AUDIO {} Hz", next));
                    let device_uid = crate::settings::load_audio()
                        .map(|stored| stored.device_uid)
                        .unwrap_or_default();
                    crate::settings::save_audio(&crate::settings::AudioSettings {
                        sample_rate: next,
                        buffer_size: rate_state.get(),
                        device_uid,
                        low_latency_mode: crate::settings::load_audio()
                            .is_some_and(|stored| stored.low_latency_mode),
                    });
                } else {
                    rate_status.set("AUDIO CONFIG FAILED".to_owned());
                }
            });
        let buffer_core = self.core.clone();
        let buffer_state = self.audio_buffer.clone();
        let buffer_sample_rate = self.sample_rate.clone();
        let buffer_status = self.status.clone();
        let buffer_feedback = self.transport_feedback.clone();
        let buffer_button = ButtonView::new(format!("{audio_buffer} spl"))
            .action_id("audio.buffer_cycle")
            .secondary()
            .on_press(move |_| {
                const SIZES: [u32; 7] = [32, 64, 128, 256, 512, 1024, 2048];
                let Some(core) = &buffer_core else { return };
                let next = SIZES
                    .iter()
                    .copied()
                    .find(|size| *size > buffer_state.get())
                    .unwrap_or(SIZES[0]);
                let rate = buffer_sample_rate.get().max(1.0) as u32;
                if core.apply_audio_config(rate, next) {
                    buffer_state.set(next);
                    buffer_status.set(format!("AUDIO BUFFER {}", next));
                    let device_uid = crate::settings::load_audio()
                        .map(|stored| stored.device_uid)
                        .unwrap_or_default();
                    crate::settings::save_audio(&crate::settings::AudioSettings {
                        sample_rate: rate,
                        buffer_size: next,
                        device_uid,
                        low_latency_mode: crate::settings::load_audio()
                            .is_some_and(|stored| stored.low_latency_mode),
                    });
                } else {
                    buffer_status.set("AUDIO CONFIG FAILED".to_owned());
                    buffer_feedback.set(Some("Audio buffer could not be changed".to_owned()));
                }
            });
        let reconnect_core = self.core.clone();
        let reconnect_button = ButtonView::new("RECONNECT")
            .action_id("audio.reconnect")
            .secondary()
            .on_press(move |_| {
                if let Some(core) = &reconnect_core {
                    core.try_reconnect_audio_device();
                }
            });
        // Device cycle + select (on_select_device): the cycle picks
        // a pending index, USE applies it at the current config values.
        let device_list = self.audio_devices.get();
        let pending_index = self
            .device_index
            .get()
            .min(device_list.len().saturating_sub(1) as u32);
        let device_name = device_list
            .get(pending_index as usize)
            .map(|device| device.name.clone())
            .unwrap_or_else(|| "no device".to_owned());
        let cycle_state = self.device_index.clone();
        let device_count_for_cycle = device_list.len() as u32;
        let device_button = ButtonView::new(format!("DEVICE: {device_name}"))
            .action_id("audio.device_cycle")
            .secondary()
            .on_press(move |_| {
                if device_count_for_cycle > 0 {
                    cycle_state.set((cycle_state.get() + 1) % device_count_for_cycle);
                }
            });
        let use_core = self.core.clone();
        let use_devices = self.audio_devices.clone();
        let use_index = self.device_index.clone();
        let use_buffer = self.audio_buffer.clone();
        let use_sample_rate = self.sample_rate.clone();
        let use_status = self.status.clone();
        let use_button = ButtonView::new("USE")
            .action_id("audio.device_select")
            .secondary()
            .on_press(move |_| {
                let Some(core) = &use_core else { return };
                let devices = use_devices.get();
                let index = use_index.get().min(devices.len().saturating_sub(1) as u32) as usize;
                let Some(device) = devices.get(index) else {
                    return;
                };
                let sample_rate = match use_sample_rate.get().round() as u32 {
                    44_100 | 48_000 | 88_200 | 96_000 | 192_000 => {
                        use_sample_rate.get().round() as u32
                    }
                    _ => 48_000,
                };
                let buffer_size = match use_buffer.get() {
                    32 | 64 | 128 | 256 | 512 | 1024 | 2048 => use_buffer.get(),
                    _ => 256,
                };
                if core.select_audio_device(device.id, sample_rate, buffer_size) {
                    use_status.set(format!("AUDIO DEVICE SELECTED: {}", device.name));
                    crate::settings::save_audio(&crate::settings::AudioSettings {
                        sample_rate,
                        buffer_size,
                        device_uid: device.uid.clone(),
                        low_latency_mode: crate::settings::load_audio()
                            .is_some_and(|stored| stored.low_latency_mode),
                    });
                } else {
                    use_status.set("DEVICE SELECTION FAILED".to_owned());
                }
            });
        let device_rate = self.device_sample_rate.get();
        let io_rate = if device_rate > 0.0 && (device_rate - sample_rate).abs() >= 1.0 {
            format!(" · {:.1} kHz I/O", device_rate / 1000.0)
        } else {
            String::new()
        };
        // Metronome count-in (pre-count) length for record starts.
        let precount_state = self.precount_bars.clone();
        let bars = self.precount_bars.get().min(4);
        let mut precount_options = vec![SelectOption::new("0", "No count-in")];
        for value in 1..=4u32 {
            precount_options.push(SelectOption::new(
                value.to_string(),
                format!("{value} bar{} click", if value == 1 { "" } else { "s" }),
            ));
        }
        let precount_selector = SelectView::new(bars.to_string(), precount_options)
            .action_id("audio.precount")
            .on_change(move |value| {
                let bars = value.parse::<u32>().unwrap_or(1).clamp(0, 4);
                precount_state.set(bars);
            });

        let low_latency_core = self.core.clone();
        let low_latency_state = self.low_latency_mode.clone();
        let low_latency_sample_rate = self.sample_rate.clone();
        let low_latency_buffer = self.audio_buffer.clone();
        let low_latency_on = self.low_latency_mode.get();
        let low_latency_button = ButtonView::new("LOW LATENCY")
            .action_id("audio.low_latency_toggle")
            .tooltip("Constrain plugin delay compensation for lower monitoring latency")
            .on_press(move |_| {
                let Some(core) = &low_latency_core else {
                    return;
                };
                let next = !low_latency_state.get();
                if core.set_low_latency_mode(next) {
                    low_latency_state.set(core.low_latency_mode());
                    let sample_rate = match low_latency_sample_rate.get().round() as u32 {
                        44_100 | 48_000 | 88_200 | 96_000 | 192_000 => {
                            low_latency_sample_rate.get().round() as u32
                        }
                        _ => 48_000,
                    };
                    let buffer_size = match low_latency_buffer.get() {
                        32 | 64 | 128 | 256 | 512 | 1024 | 2048 => low_latency_buffer.get(),
                        _ => 256,
                    };
                    let device_uid = crate::settings::load_audio()
                        .map(|stored| stored.device_uid)
                        .unwrap_or_default();
                    crate::settings::save_audio(&crate::settings::AudioSettings {
                        sample_rate,
                        buffer_size,
                        device_uid,
                        low_latency_mode: next,
                    });
                }
            });
        let low_latency_button = if low_latency_on {
            low_latency_button.primary()
        } else {
            low_latency_button.secondary()
        };

        let audio_card = View::Card(vec![
            View::HStack(vec![
                icon("audio"),
                View::Text("AUDIO".to_owned()),
                device_button.into(),
                use_button.into(),
                rate_button.into(),
                buffer_button.into(),
                reconnect_button.into(),
                View::Caption(format!(
                    "{} devices · {} · {:.1}ms{io_rate}",
                    audio_devices,
                    if audio_ready { "READY" } else { "NO DEVICE" },
                    self.io_latency_ms.get()
                )),
            ]),
            View::HStack(vec![
                View::Caption("RECORD COUNT-IN".to_owned()),
                View::from(precount_selector).frame(Some(160), Some(32)),
                View::Caption("LOW LATENCY".to_owned()),
                low_latency_button.into(),
            ]),
        ]);

        audio_card
    }
}
