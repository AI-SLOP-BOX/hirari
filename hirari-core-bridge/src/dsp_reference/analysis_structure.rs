//! Frozen arrangement-section oracle (bar-block segmentation policy).

#[no_mangle]
pub unsafe extern "C" fn hirari_analysis_structure_reference(
    _region_starts: *const u64,
    _region_count: usize,
    total_length: u64,
    bpm: f64,
    sample_rate: f64,
    tension: f32,
    valence: f32,
    starts: *mut u64,
    ends: *mut u64,
    kinds: *mut u8,
    energies: *mut f32,
    motivic_ids: *mut u32,
    flows: *mut f32,
    capacity: usize,
) -> usize {
    #[derive(Clone, Copy)]
    struct Section {
        start: u64,
        end: u64,
        kind: u8,
        energy: f32,
        motivic: u32,
        flow: f32,
    }

    // Admission mirrors the production kernel
    // (`analysis_views::analysis_structure_sections`): the shared tempo
    // and rate ranges (BPM 20..=300, 8_000..=384_000 Hz) with finite
    // tension/valence, else no sections. Without this gate the oracle
    // sized sections by tempos/rates no production path accepts, and a
    // zero BPM saturated the block length to `u64::MAX`.
    if !bpm.is_finite()
        || !(20.0..=300.0).contains(&bpm)
        || !crate::dsp_limits::is_supported_sample_rate(sample_rate)
        || !tension.is_finite()
        || !valence.is_finite()
    {
        return 0;
    }

    let samples_per_beat = (60.0 / bpm) * sample_rate;
    let bar_block = (samples_per_beat * 4.0 * 8.0) as u64;
    if bar_block == 0 {
        return 0;
    }
    let mut sections: Vec<Section> = Vec::new();
    let mut t = 0u64;
    while t < total_length {
        let energy = tension;
        let kind = if energy > 0.8 {
            2
        } else if energy < 0.2 {
            1
        } else {
            3
        };
        sections.push(Section {
            start: t,
            end: (t + bar_block).min(total_length),
            kind,
            energy,
            motivic: (energy * 1000.0) as u32,
            flow: tension * valence,
        });
        t += bar_block;
    }
    sections.sort_by(|a, b| a.start.cmp(&b.start));
    for index in 1..sections.len() {
        let previous = sections[index - 1].energy;
        if (sections[index].energy - previous).abs() > 0.5 {
            sections[index].energy = previous + (sections[index].energy - previous) * 0.5;
        }
    }
    if sections.len() > capacity
        || starts.is_null()
        || ends.is_null()
        || kinds.is_null()
        || energies.is_null()
        || motivic_ids.is_null()
        || flows.is_null()
    {
        return 0;
    }
    for (index, section) in sections.iter().enumerate() {
        *starts.add(index) = section.start;
        *ends.add(index) = section.end;
        *kinds.add(index) = section.kind;
        *energies.add(index) = section.energy;
        *motivic_ids.add(index) = section.motivic;
        *flows.add(index) = section.flow;
    }
    sections.len()
}

#[cfg(test)]
mod tests {
    use super::hirari_analysis_structure_reference;

    fn run(
        total_length: u64,
        bpm: f64,
        sample_rate: f64,
        tension: f32,
        valence: f32,
    ) -> (usize, Vec<u64>, Vec<u64>) {
        let mut starts = vec![u64::MAX; 8];
        let mut ends = vec![u64::MAX; 8];
        let mut kinds = vec![u8::MAX; 8];
        let mut energies = vec![f32::NAN; 8];
        let mut motivic_ids = vec![u32::MAX; 8];
        let mut flows = vec![f32::NAN; 8];
        let count = unsafe {
            hirari_analysis_structure_reference(
                std::ptr::null(),
                0,
                total_length,
                bpm,
                sample_rate,
                tension,
                valence,
                starts.as_mut_ptr(),
                ends.as_mut_ptr(),
                kinds.as_mut_ptr(),
                energies.as_mut_ptr(),
                motivic_ids.as_mut_ptr(),
                flows.as_mut_ptr(),
                starts.len(),
            )
        };
        (count, starts, ends)
    }

    #[test]
    fn out_of_shared_tempo_or_rate_yields_no_sections() {
        // Mirrors the production kernel's refusal: outside BPM 20..=300
        // and 8_000..=384_000 Hz (or with a non-finite tension/valence)
        // no sections are produced and the output buffers stay untouched.
        for rejected_bpm in [0.0, -120.0, 19.9, 300.1, 1_000.0, f64::NAN, f64::INFINITY] {
            let (count, starts, ends) = run(1000, rejected_bpm, 48_000.0, 0.5, 0.5);
            assert_eq!(count, 0, "bpm {rejected_bpm} must be refused");
            assert!(
                starts.iter().all(|value| *value == u64::MAX),
                "bpm {rejected_bpm} must not write sections"
            );
            assert!(ends.iter().all(|value| *value == u64::MAX));
        }
        for rejected_rate in [0.0, 100.0, 7_999.9, 384_000.1, 1.0e9, f64::NAN, f64::INFINITY] {
            let (count, starts, ends) = run(1000, 120.0, rejected_rate, 0.5, 0.5);
            assert_eq!(count, 0, "sample_rate {rejected_rate} must be refused");
            assert!(starts.iter().all(|value| *value == u64::MAX));
            assert!(ends.iter().all(|value| *value == u64::MAX));
        }
        for (tension, valence) in [(f32::NAN, 0.5), (0.5, f32::INFINITY)] {
            let (count, ..) = run(1000, 120.0, 48_000.0, tension, valence);
            assert_eq!(count, 0, "non-finite tension/valence must be refused");
        }
    }

    #[test]
    fn shared_range_bounds_still_produce_sections() {
        for (bpm, rate) in [(20.0, 8_000.0), (300.0, 384_000.0), (120.0, 48_000.0)] {
            let (count, starts, ends) = run(1000, bpm, rate, 0.5, 0.5);
            assert_eq!(count, 1, "bpm {bpm} rate {rate}");
            assert_eq!((starts[0], ends[0]), (0, 1000));
        }
        let (count, starts, ends) = run(1_600_000, 120.0, 48_000.0, 0.9, 0.5);
        assert_eq!(count, 3);
        assert_eq!((starts[0], ends[0]), (0, 768_000));
        assert_eq!((starts[1], ends[1]), (768_000, 1_536_000));
        assert_eq!((starts[2], ends[2]), (1_536_000, 1_600_000));
    }
}
