

pub(in crate::dawproject) fn plugin_devices_xml(
    track: &ProjectTrack,
    document: &ProjectDocument,
) -> (String, HashMap<(u32, u32), String>) {
    let mut instances = document
        .plugin_instances
        .iter()
        .filter(|instance| instance.track_id == track.id)
        .collect::<Vec<_>>();
    instances.sort_by_key(|instance| instance.slot_index);
    let mut devices = String::new();
    let mut parameter_refs = HashMap::new();
    for instance in instances {
        let (tag, format_name) = match &instance.format {
            crate::project_contracts::PluginFormat::Clap => ("ClapPlugin", "CLAP"),
            crate::project_contracts::PluginFormat::Vst3 => ("Vst3Plugin", "VST3"),
            crate::project_contracts::PluginFormat::AudioUnit => ("AuPlugin", "AU"),
            crate::project_contracts::PluginFormat::BuiltIn => ("Device", "Built-in"),
        };
        let device_id = format!("plugin-device-{}-{}", track.id, instance.slot_index);
        let device_role = if instance.slot_index == 0
            && matches!(track.track_type.as_str(), "Instrument" | "Midi" | "MIDI")
        {
            "instrument"
        } else {
            "audioFX"
        };
        let display_name = if instance.plugin_id.trim().is_empty() {
            format!("{format_name} Plugin")
        } else {
            instance.plugin_id.clone()
        };
        devices.push_str(&format!(
            "<{tag} id=\"{device_id}\" deviceID=\"{}\" deviceName=\"{}\" deviceRole=\"{device_role}\" loaded=\"{}\" name=\"{}\">",
            escape_xml(&instance.plugin_id),
            escape_xml(&display_name),
            !instance.offline && !instance.quarantined,
            escape_xml(&display_name)
        ));
        let slot_values = track
            .plugin_parameter_values
            .get(instance.slot_index as usize)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut parameter_values = std::collections::BTreeMap::<u32, f32>::new();
        if instance.parameter_ids.is_empty() {
            for (parameter_id, value) in slot_values.iter().copied().enumerate() {
                if let Ok(parameter_id) = u32::try_from(parameter_id) {
                    parameter_values.insert(parameter_id, value);
                }
            }
        } else {
            for (index, id) in instance.parameter_ids.iter().enumerate() {
                let Some(parameter_id) = id.parse::<u32>().ok() else {
                    continue;
                };
                if let Some(value) = instance
                    .parameter_values
                    .get(index)
                    .copied()
                    .or_else(|| slot_values.get(index).copied())
                {
                    parameter_values.insert(parameter_id, value);
                }
            }
        }
        for lane in track
            .plugin_automation
            .iter()
            .filter(|lane| lane.plugin_index == instance.slot_index)
        {
            parameter_values
                .entry(lane.parameter_id)
                .or_insert_with(|| {
                    lane.points
                        .first()
                        .map(|point| point.normalized as f32)
                        .unwrap_or(0.0)
                });
        }
        devices.push_str("<Parameters>");
        for (parameter_id, value) in parameter_values {
            if i32::try_from(parameter_id).is_err() {
                continue;
            }
            let reference = format!(
                "plugin-parameter-{}-{}-{}",
                track.id, instance.slot_index, parameter_id
            );
            devices.push_str(&format!(
                "<RealParameter id=\"{reference}\" name=\"Parameter {parameter_id}\" parameterID=\"{parameter_id}\" unit=\"normalized\" min=\"0\" max=\"1\" value=\"{:.9}\"/>",
                value.clamp(0.0, 1.0)
            ));
            parameter_refs.insert((instance.slot_index, parameter_id), reference);
        }
        devices.push_str("</Parameters>");
        devices.push_str(&format!(
            "<Enabled id=\"plugin-enabled-{}-{}\" name=\"Enabled\" value=\"{}\"/></{tag}>",
            track.id, instance.slot_index, !instance.bypassed
        ));
    }
    (devices, parameter_refs)
}

pub(in crate::dawproject) fn plugin_automation_points_xml(
    points: &[crate::plugin_parameters::PluginAutomationPoint],
    sample_rate: f64,
    tempo_events: &[TempoEventContract],
    base_bpm: f64,
) -> Result<String> {
    let mut xml = String::with_capacity(points.len().saturating_mul(96));
    let mut flattened = Vec::with_capacity(points.len());
    for (index, point) in points.iter().enumerate() {
        if flattened.last().is_none() {
            flattened.push((point.sample, point.normalized));
        }
        let Some(next) = points.get(index + 1) else {
            continue;
        };
        if point.curve != 0.0 && next.sample.saturating_sub(point.sample) > 1 {
            const CURVE_SUBDIVISIONS: u64 = 8;
            for subdivision in 1..CURVE_SUBDIVISIONS {
                let sample = point.sample.saturating_add(
                    ((next.sample - point.sample) as f64 * subdivision as f64
                        / CURVE_SUBDIVISIONS as f64)
                        .round() as u64,
                );
                if sample <= point.sample || sample >= next.sample {
                    continue;
                }
                let amount = (sample - point.sample) as f64 / (next.sample - point.sample) as f64;
                let shaped = f64::from(crate::automation::curve_eval::shaped_amount(
                    amount as f32,
                    point.curve as f32,
                ));
                flattened.push((
                    sample,
                    point.normalized + (next.normalized - point.normalized) * shaped,
                ));
            }
        }
        flattened.push((next.sample, next.normalized));
        if flattened.len() > crate::project::MAX_PROJECT_REGIONS {
            bail!("flattened plug-in automation exceeds the DAWproject point limit");
        }
    }
    for (sample, value) in flattened {
        let beat = samples_to_beats(sample, sample_rate, tempo_events, base_bpm)?;
        xml.push_str(&format!(
            "<RealPoint time=\"{beat:.9}\" value=\"{:.9}\" interpolation=\"linear\"/>",
            value
        ));
    }
    Ok(xml)
}

pub(in crate::dawproject) fn automation_points_xml(
    points: &[AutomationPointContract],
    sample_rate: f64,
    tempo_events: &[crate::project_contracts::TempoEventContract],
    base_bpm: f64,
    normalize: impl Fn(f32) -> f64,
) -> Result<String> {
    let mut xml = String::with_capacity(points.len().saturating_mul(96));
    for point in points {
        if point.time > u64::MAX as f64 {
            bail!("automation point time exceeds the project timeline range");
        }
        let beat = samples_to_beats(point.time as u64, sample_rate, tempo_events, base_bpm)?;
        xml.push_str(&format!(
            "<RealPoint time=\"{beat:.9}\" value=\"{:.9}\" interpolation=\"linear\"/>",
            normalize(point.value)
        ));
    }
    Ok(xml)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(
        track_id: u32,
        pitch: u8,
        start_sample: u64,
    ) -> crate::project_contracts::MidiNoteContract {
        crate::project_contracts::MidiNoteContract {
            track_id,
            region_id: 0,
            pitch,
            midi_channel: 0,
            articulation: 0,
            velocity: 100,
            start_sample,
            length_samples: 4_800,
            lyric: String::new(),
            phoneme: String::new(),
            pitch_curve_cents: Vec::new(),
            vibrato_depth_cents: 0,
            vibrato_rate_millihz: 5_000,
            portamento_samples: 0,
            probability: 100,
            repeat_count: 1,
            take_id: 0,
            voice: 0,
            grace: false,
            stem_up: None,
            fermata: false,
            volta: 0,
            slur_start: false,
            slur_end: false,
            hairpin: 0,
            breath: false,
            ottava: 0,
            ornament: 0,
            arpeggio: false,
            tremolo: 0,
            gliss_start: false,
            gliss_end: false,
            cue: false,
            harmonic: false,
            fingering: 0,
            let_ring: false,
            slash_head: false,
            string_number: 0,
            parenthesized: false,
            note_expression: Vec::new(),
        
     
         muted: false,}
    }

    #[test]
    fn exports_are_byte_reproducible_and_notes_read_chronologically() {
        let root = std::env::temp_dir().join(format!(
            "hirari-dawproject-deterministic-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let layout = r#"[{"id":7,"name":"Vocal","type":"Midi","regions":[]}]"#;
        let mut document =
            ProjectDocument::from_layout_json("Det", 120.0, 48_000.0, layout).unwrap();
        // Deliberately out of chronological order in the document.
        document.midi_notes = vec![note(7, 60, 9_600), note(7, 64, 0)];
        let source = root.join("song.hirari");
        let first = root.join("one.dawproject");
        let second = root.join("two.dawproject");
        export_dawproject_file(&document, &source, &first).unwrap();
        export_dawproject_file(&document, &source, &second).unwrap();
        assert_eq!(
            fs::read(&first).unwrap(),
            fs::read(&second).unwrap(),
            "identical content must export byte-identically"
        );

        let mut archive = ZipArchive::new(File::open(&first).unwrap()).unwrap();
        for index in 0..archive.len() {
            let entry = archive.by_index(index).unwrap();
            let stamp = entry.last_modified().expect("entries carry a timestamp");
            assert_eq!(
                (stamp.year(), stamp.month(), stamp.day()),
                (1980, 1, 1),
                "entry {} must not embed wall-clock time",
                entry.name().unwrap_or_default()
            );
        }
        let mut project_xml = String::new();
        archive
            .by_name("project.xml")
            .unwrap()
            .read_to_string(&mut project_xml)
            .unwrap();
        let early = project_xml.find("key=\"64\"").expect("early note present");
        let late = project_xml.find("key=\"60\"").expect("late note present");
        assert!(
            early < late,
            "notes must be written chronologically: {project_xml}"
        );
        // Batches 462/506: plain notes carry no notation-authorship
        // attributes (historical byte shape preserved).
        assert!(
            !project_xml.contains("voice=")
                && !project_xml.contains("grace=")
                && !project_xml.contains("fermata=")
                && !project_xml.contains("breath=")
                && !project_xml.contains("slur-")
                && !project_xml.contains("hairpin=")
                && !project_xml.contains("ottava=")
                && !project_xml.contains("ornament=")
                && !project_xml.contains("arpeggio=")
                && !project_xml.contains("tremolo=")
                && !project_xml.contains("gliss-")
                && !project_xml.contains("cue=")
                && !project_xml.contains("harmonic=")
                && !project_xml.contains("fingering=")
                && !project_xml.contains("let-ring=")
                && !project_xml.contains("slash-head=")
                && !project_xml.contains("string-number=")
                && !project_xml.contains("parenthesized="),
            "plain notes must not serialize notation attributes: {project_xml}"
        );
        let _ = fs::remove_dir_all(root);
    }
}
