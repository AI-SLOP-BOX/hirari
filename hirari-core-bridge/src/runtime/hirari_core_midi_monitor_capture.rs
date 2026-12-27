/// Live-input capture into the MIDI monitor. `poll_midi_input_json` hands
/// back the host wire shape (`[{"source_unique_id":N,"host_time":N,
/// "data_hex":"..."}]`); every channel-voice message inside a packet is
/// recorded with the packet's host time so the MIDI monitor UI shows what
/// the engine actually received. System messages and malformed packets are
/// skipped; the return value is the number of recorded events.
impl HirariCore {
    pub fn midi_monitor_capture_enabled(&self) -> bool {
        self.midi_monitor_capture_enabled
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn set_midi_monitor_capture(&self, enabled: bool) {
        self.midi_monitor_capture_enabled
            .store(enabled, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn record_midi_monitor_packets_json(&self, packets_json: &str) -> usize {
        if !self.midi_monitor_capture_enabled() {
            return 0;
        }
        let trimmed = packets_json.trim();
        if trimmed.is_empty() || trimmed == "[]" {
            return 0;
        }
        let Ok(packets) = serde_json::from_str::<Vec<serde_json::Value>>(trimmed) else {
            return 0;
        };
        let mut recorded = 0usize;
        for packet in packets {
            let timestamp = packet
                .get("host_time")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            let Some(data_hex) = packet.get("data_hex").and_then(serde_json::Value::as_str) else {
                continue;
            };
            for (status, data1, data2) in decode_monitor_channel_messages(data_hex) {
                if self.push_midi_monitor_event(timestamp, status, data1, data2) {
                    recorded += 1;
                }
            }
        }
        recorded
    }
}

/// Decodes channel-voice messages from one hex packet with running-status
/// handling, matching the wire grammar the piano learn / recording decoders
/// use. System messages (0xF0..) are skipped; a split message at the packet
/// tail is dropped.
fn decode_monitor_channel_messages(data_hex: &str) -> Vec<(u8, u8, u8)> {
    let bytes: Vec<u8> = data_hex
        .as_bytes()
        .chunks_exact(2)
        .filter_map(|pair| {
            let high = (pair[0] as char).to_digit(16)?;
            let low = (pair[1] as char).to_digit(16)?;
            Some(((high << 4) | low) as u8)
        })
        .collect();
    let mut events = Vec::new();
    let mut running_status: Option<u8> = None;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte >= 0xf8 {
            index += 1;
            continue;
        }
        if byte >= 0x80 {
            if byte >= 0xf0 {
                running_status = None;
                index += 1;
                while index < bytes.len() && bytes[index] < 0x80 {
                    index += 1;
                }
                continue;
            }
            running_status = Some(byte);
            index += 1;
            continue;
        }
        let Some(status) = running_status else {
            index += 1;
            continue;
        };
        let kind = status & 0xf0;
        let data_len = if matches!(kind, 0xc0 | 0xd0) { 1 } else { 2 };
        if index + data_len > bytes.len() {
            break;
        }
        let data1 = bytes[index];
        let data2 = if data_len == 2 { bytes[index + 1] } else { 0 };
        if data1 < 128 && data2 < 128 {
            events.push((status, data1, data2));
        }
        index += data_len;
    }
    events
}
