// Piano-roll selection inspector line: count, pitch range, velocity range,
// length range and time span of the selected notes on the edited track.
// Reads only the mirrored note tuples so it stays pure and testable.

const INSPECTOR_NOTE_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

fn inspector_note_name(pitch: u8) -> String {
    format!(
        "{}{}",
        INSPECTOR_NOTE_NAMES[(pitch % 12) as usize],
        i32::from(pitch) / 12 - 1
    )
}

pub(in crate::ameui) fn piano_selection_summary(
    notes: &[(u32, u8, u8, f32, f32)],
    track_id: u32,
    primary: Option<usize>,
    multi: &[usize],
) -> String {
    let mut indexes = multi.to_vec();
    if let Some(primary) = primary {
        if !indexes.contains(&primary) {
            indexes.push(primary);
        }
    }
    indexes.sort_unstable();
    indexes.dedup();
    if indexes.is_empty() {
        return "SEL NONE · SELECT NOTES TO EDIT".to_owned();
    }
    let mut on_track = 0usize;
    let mut skipped = 0usize;
    let mut min_pitch = u8::MAX;
    let mut max_pitch = 0u8;
    let mut min_velocity = u8::MAX;
    let mut max_velocity = 0u8;
    let mut min_length = f32::INFINITY;
    let mut max_length = f32::NEG_INFINITY;
    let mut min_start = f32::INFINITY;
    let mut max_end = f32::NEG_INFINITY;
    for index in indexes {
        let Some(&(note_track, pitch, velocity, start, length)) = notes.get(index) else {
            continue;
        };
        if note_track != track_id {
            skipped += 1;
            continue;
        }
        on_track += 1;
        min_pitch = min_pitch.min(pitch);
        max_pitch = max_pitch.max(pitch);
        min_velocity = min_velocity.min(velocity);
        max_velocity = max_velocity.max(velocity);
        min_length = min_length.min(length);
        max_length = max_length.max(length);
        min_start = min_start.min(start);
        max_end = max_end.max(start + length);
    }
    if on_track == 0 {
        return format!("SEL {skipped} OFF-TRACK NOTE(S) SKIPPED");
    }
    let pitch_range = if min_pitch == max_pitch {
        inspector_note_name(min_pitch)
    } else {
        format!(
            "{}–{}",
            inspector_note_name(min_pitch),
            inspector_note_name(max_pitch)
        )
    };
    let mut parts = vec![
        format!(
            "SEL {on_track} NOTE{}",
            if on_track == 1 { "" } else { "S" }
        ),
        format!("PITCH {pitch_range}"),
        format!("VEL {min_velocity}–{max_velocity}"),
        format!("LEN {min_length:.2}–{max_length:.2} BEAT"),
        format!("TIME {min_start:.2}–{max_end:.2} BEAT"),
    ];
    if skipped > 0 {
        parts.push(format!("{skipped} OFF-TRACK"));
    }
    parts.join(" · ")
}

#[cfg(test)]
mod selection_inspector_tests {
    use super::*;

    #[test]
    fn selection_summary_reports_ranges_and_skips_other_tracks() {
        let notes = vec![
            (7u32, 60u8, 100u8, 0.0f32, 0.25f32),
            (7, 64, 80, 1.0, 0.5),
            (9, 72, 127, 2.0, 0.25),
        ];
        let summary = piano_selection_summary(&notes, 7, Some(0), &[1, 2]);
        assert!(summary.contains("SEL 2 NOTES"), "{summary}");
        assert!(summary.contains("PITCH C4–E4"), "{summary}");
        assert!(summary.contains("VEL 80–100"), "{summary}");
        assert!(summary.contains("LEN 0.25–0.50 BEAT"), "{summary}");
        assert!(summary.contains("TIME 0.00–1.50 BEAT"), "{summary}");
        assert!(summary.contains("1 OFF-TRACK"), "{summary}");
        assert_eq!(
            piano_selection_summary(&notes, 7, None, &[]),
            "SEL NONE · SELECT NOTES TO EDIT"
        );
        assert_eq!(
            piano_selection_summary(&notes, 7, Some(2), &[]),
            "SEL 1 OFF-TRACK NOTE(S) SKIPPED"
        );
        let single = piano_selection_summary(&notes, 7, Some(0), &[]);
        assert!(single.contains("SEL 1 NOTE ·"), "{single}");
        assert!(single.contains("PITCH C4"), "{single}");
    }
}
