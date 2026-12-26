

impl crate::AudioEngine {


    pub fn shift_region_audio_note_segment_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        delta_cents: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_shift_segment_formant(
                host(self),
                tid,
                rid,
                segment_start,
                delta_cents,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn shift_region_audio_note_selected_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        delta_cents: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_shift_selected_segment_formant(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                delta_cents,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn shift_region_audio_note_formant(
        &self,
        tid: u32,
        rid: u32,
        delta_cents: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_shift_formant(
                host(self),
                tid,
                rid,
                delta_cents,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn snap_region_audio_note_anchor_positions(
        &self,
        tid: u32,
        rid: u32,
        plan: &[(f64, f64, f64)],
    ) -> Option<usize> {
        let flat: Vec<f64> = plan.iter().flat_map(|(a, b, c)| [*a, *b, *c]).collect();
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_snap_anchor_positions(
                host(self),
                tid,
                rid,
                if flat.is_empty() {
                    std::ptr::null()
                } else {
                    flat.as_ptr()
                },
                plan.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn replace_region_audio_note_segments_edit(
        &self,
        tid: u32,
        rid: u32,
        segments: &[crate::ffi::NativeNoteSegment],
    ) -> bool {
        let flat: Vec<f64> = segments
            .iter()
            .flat_map(|s| {
                [
                    s.startSeconds,
                    s.endSeconds,
                    s.detectedPitchCents,
                    s.pitchOffsetCents,
                    s.formantOffsetCents,
                ]
            })
            .collect();
        unsafe {
            region_edit_host::hirari_region_edit_note_replace_segments(
                host(self),
                tid,
                rid,
                if flat.is_empty() {
                    std::ptr::null()
                } else {
                    flat.as_ptr()
                },
                segments.len(),
            )
        }
    }

    /// Read-only VariAudio segment snapshot as
    /// `(start_seconds, end_seconds, detected_pitch_cents, pitch_offset_cents)`
    /// tuples in store order. Empty when the region has no segments.
    pub fn region_audio_note_segments(&self, tid: u32, rid: u32) -> Vec<(f64, f64, f64, f64)> {
        let mut count = 0usize;
        let _ = unsafe {
            region_edit_host::hirari_region_edit_note_segments_snapshot(
                host(self),
                tid,
                rid,
                std::ptr::null_mut(),
                0,
                &mut count,
            )
        };
        if count == 0 || count > 8192 {
            return Vec::new();
        }
        let mut values = vec![0.0f64; count * 4];
        let mut written = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_segments_snapshot(
                host(self),
                tid,
                rid,
                values.as_mut_ptr(),
                values.len(),
                &mut written,
            )
        };
        if !applied || written != count {
            return Vec::new();
        }
        values
            .chunks_exact(4)
            .map(|chunk| (chunk[0], chunk[1], chunk[2], chunk[3]))
            .collect()
    }

    /// Read-only anchor snapshot for one segment as
    /// `(position_seconds, pitch_cents, formant_cents)` triples in
    /// store order. Empty when the segment is unknown or unanchored.
    pub fn region_audio_note_segment_anchors(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Vec<(f64, f64, f64)> {
        let mut count = 0usize;
        let _ = unsafe {
            region_edit_host::hirari_region_edit_note_segment_anchors_snapshot(
                host(self),
                tid,
                rid,
                segment_start,
                std::ptr::null_mut(),
                0,
                &mut count,
            )
        };
        if count == 0 || count > 8192 {
            return Vec::new();
        }
        let mut values = vec![0.0f64; count * 3];
        let mut written = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_segment_anchors_snapshot(
                host(self),
                tid,
                rid,
                segment_start,
                values.as_mut_ptr(),
                values.len(),
                &mut written,
            )
        };
        if !applied || written != count {
            return Vec::new();
        }
        values
            .chunks_exact(3)
            .map(|chunk| (chunk[0], chunk[1], chunk[2]))
            .collect()
    }

    pub fn duplicate_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        new_start: f64,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_duplicate_segment(
                host(self),
                tid,
                rid,
                segment_start,
                new_start,
            )
        }
    }

    pub fn duplicate_region_audio_note_selected_segments(
        &self,
        tid: u32,
        rid: u32,
        specs: &[(f64, f64)],
    ) -> Option<usize> {
        let flat: Vec<f64> = specs.iter().flat_map(|(a, b)| [*a, *b]).collect();
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_duplicate_selected(
                host(self),
                tid,
                rid,
                if flat.is_empty() {
                    std::ptr::null()
                } else {
                    flat.as_ptr()
                },
                specs.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn move_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        delta_seconds: f64,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_move_segment(
                host(self),
                tid,
                rid,
                segment_start,
                delta_seconds,
            )
        }
    }

    pub fn move_region_audio_note_selected_segments(
        &self,
        tid: u32,
        rid: u32,
        plan: &[(f64, f64, f64)],
    ) -> Option<usize> {
        let flat: Vec<f64> = plan.iter().flat_map(|(a, b, c)| [*a, *b, *c]).collect();
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_move_selected(
                host(self),
                tid,
                rid,
                if flat.is_empty() {
                    std::ptr::null()
                } else {
                    flat.as_ptr()
                },
                plan.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn trim_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        new_start: f64,
        new_end: f64,
    ) -> bool {
        self.quantize_region_audio_note_timing(tid, rid, &[(segment_start, new_start, new_end)])
            == Some(1)
    }

    pub fn quantize_region_audio_note_timing(
        &self,
        tid: u32,
        rid: u32,
        plan: &[(f64, f64, f64)],
    ) -> Option<usize> {
        let flat: Vec<f64> = plan.iter().flat_map(|(a, b, c)| [*a, *b, *c]).collect();
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_quantize_timing(
                host(self),
                tid,
                rid,
                if flat.is_empty() {
                    std::ptr::null()
                } else {
                    flat.as_ptr()
                },
                plan.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn quantize_region_audio_note_segment_anchors(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        root_note: i32,
        scale_mask: u16,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_quantize_segment_anchors(
                host(self),
                tid,
                rid,
                segment_start,
                root_note,
                scale_mask,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn quantize_region_audio_note_segment_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        root_note: i32,
        scale_mask: u16,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_quantize_segment_pitch(
                host(self),
                tid,
                rid,
                segment_start,
                root_note,
                scale_mask,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn quantize_region_audio_note_selected_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        root_note: i32,
        scale_mask: u16,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_quantize_selected_pitch(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                root_note,
                scale_mask,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn quantize_region_audio_note_selected_anchors(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        root_note: i32,
        scale_mask: u16,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_quantize_selected_anchors(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                root_note,
                scale_mask,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn quantize_region_audio_note_anchors(
        &self,
        tid: u32,
        rid: u32,
        root_note: i32,
        scale_mask: u16,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_quantize_anchors(
                host(self),
                tid,
                rid,
                root_note,
                scale_mask,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn remove_region_audio_note_anchor(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        position_seconds: f64,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_remove_anchor(
                host(self),
                tid,
                rid,
                segment_start,
                position_seconds,
            )
        }
    }

    pub fn set_region_audio_note_segment_formant_target(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        target_cents: f64,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_set_formant_target(
                host(self),
                tid,
                rid,
                segment_start,
                target_cents,
            )
        }
    }

    pub fn set_region_audio_note_selected_formant_target(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        target_cents: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_set_selected_formant_target(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                target_cents,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn set_region_audio_note_segment_pitch_target(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        target_pitch: f64,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_set_pitch_target(
                host(self),
                tid,
                rid,
                segment_start,
                target_pitch,
            )
        }
    }

    pub fn set_region_audio_note_selected_pitch_target(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        target_pitch: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_set_selected_pitch_target(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                target_pitch,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn scale_region_audio_note_formant_deviations(
        &self,
        tid: u32,
        rid: u32,
        factor: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_scale_formant(
                host(self),
                tid,
                rid,
                factor,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn scale_region_audio_note_pitch_deviations(
        &self,
        tid: u32,
        rid: u32,
        factor: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_scale_pitch(
                host(self),
                tid,
                rid,
                factor,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn scale_region_audio_note_segment_pitch_deviations(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        factor: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_scale_segment_pitch(
                host(self),
                tid,
                rid,
                segment_start,
                factor,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn scale_region_audio_note_selected_pitch_deviations(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        factor: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_scale_selected_pitch(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                factor,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn scale_region_audio_note_segment_formant_deviations(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        factor: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_scale_segment_formant(
                host(self),
                tid,
                rid,
                segment_start,
                factor,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn scale_region_audio_note_selected_formant_deviations(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
        factor: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_scale_selected_formant(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                factor,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn smooth_region_audio_note_formant(&self, tid: u32, rid: u32) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_smooth_formant(
                host(self),
                tid,
                rid,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn flatten_region_audio_note_formant(&self, tid: u32, rid: u32) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_flatten_formant(
                host(self),
                tid,
                rid,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn flatten_region_audio_note_pitch(&self, tid: u32, rid: u32) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_flatten(host(self), tid, rid, &mut changed)
        };
        applied.then_some(changed)
    }

    pub fn smooth_region_audio_note_pitch(&self, tid: u32, rid: u32) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_smooth(host(self), tid, rid, &mut changed)
        };
        applied.then_some(changed)
    }

    pub fn smooth_region_audio_note_segment_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_smooth_segment_pitch(
                host(self),
                tid,
                rid,
                segment_start,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }
}
