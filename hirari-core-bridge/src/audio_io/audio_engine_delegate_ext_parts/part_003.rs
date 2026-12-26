

impl crate::AudioEngine {


    pub fn smooth_region_audio_note_selected_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_smooth_selected_pitch(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn smooth_region_audio_note_segment_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_smooth_segment_formant(
                host(self),
                tid,
                rid,
                segment_start,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn smooth_region_audio_note_selected_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_smooth_selected_formant(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn flatten_region_audio_note_segment_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_flatten_segment_pitch(
                host(self),
                tid,
                rid,
                segment_start,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn flatten_region_audio_note_selected_pitch(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_flatten_selected_pitch(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn flatten_region_audio_note_segment_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_flatten_segment_formant(
                host(self),
                tid,
                rid,
                segment_start,
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn flatten_region_audio_note_selected_formant(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_flatten_selected_formant(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn join_region_audio_note_segment(&self, tid: u32, rid: u32, segment_start: f64) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_join(host(self), tid, rid, segment_start)
        }
    }

    pub fn join_region_audio_note_selected_segments(
        &self,
        tid: u32,
        rid: u32,
        segment_starts: &[f64],
    ) -> Option<usize> {
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_join_selected(
                host(self),
                tid,
                rid,
                if segment_starts.is_empty() {
                    std::ptr::null()
                } else {
                    segment_starts.as_ptr()
                },
                segment_starts.len(),
                &mut changed,
            )
        };
        applied.then_some(changed)
    }

    pub fn split_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        at_seconds: f64,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_split(
                host(self),
                tid,
                rid,
                segment_start,
                at_seconds,
            )
        }
    }

    pub fn split_region_audio_note_selected_segments(
        &self,
        tid: u32,
        rid: u32,
        specs: &[(f64, f64)],
    ) -> Option<usize> {
        let flat: Vec<f64> = specs.iter().flat_map(|(a, b)| [*a, *b]).collect();
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_split_selected(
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

    pub fn warp_region_audio_note_segment(
        &self,
        tid: u32,
        rid: u32,
        segment_start: f64,
        new_start: f64,
        new_end: f64,
    ) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_warp(
                host(self),
                tid,
                rid,
                segment_start,
                new_start,
                new_end,
            )
        }
    }

    pub fn warp_region_audio_note_selected_segments(
        &self,
        tid: u32,
        rid: u32,
        specs: &[(f64, f64, f64)],
    ) -> Option<usize> {
        let flat: Vec<f64> = specs.iter().flat_map(|(a, b, c)| [*a, *b, *c]).collect();
        let mut changed = 0usize;
        let applied = unsafe {
            region_edit_host::hirari_region_edit_note_warp_selected(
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

    pub fn remove_region_audio_note_segment(&self, tid: u32, rid: u32, segment_start: f64) -> bool {
        unsafe {
            region_edit_host::hirari_region_edit_note_remove(host(self), tid, rid, segment_start)
        }
    }

    pub fn start_region_audio_note_analysis(&self, tid: u32, rid: u32, sample_rate: f64) -> bool {
        unsafe {
            region_jobs::hirari_region_pitch_analysis_start(host(self), tid, rid, sample_rate)
        }
    }

    pub fn region_audio_note_analysis_status(&self, tid: u32, rid: u32) -> u8 {
        unsafe { region_jobs::hirari_region_pitch_analysis_status(host(self), tid, rid) }
    }

    pub fn align_regions_to_reference(
        &self,
        reference_tid: u32,
        reference_rid: u32,
        target_tids: &[u32],
        target_rids: &[u32],
    ) -> bool {
        if target_tids.is_empty()
            || target_tids.len() != target_rids.len()
            || target_tids.len() > 32
        {
            return false;
        }
        let targets: Vec<HirariRegionAlignmentTargetId> = target_tids
            .iter()
            .zip(target_rids)
            .map(|(&track_id, &region_id)| HirariRegionAlignmentTargetId {
                track_id,
                region_id,
            })
            .collect();
        unsafe {
            crate::region_time_jobs::hirari_region_align_to_reference(
                host(self),
                reference_tid,
                reference_rid,
                targets.as_ptr(),
                targets.len(),
            )
        }
    }

    pub fn region_alignment_status(&self, reference_tid: u32, reference_rid: u32) -> u8 {
        unsafe {
            crate::region_time_jobs::hirari_region_alignment_status(
                host(self),
                reference_tid,
                reference_rid,
            )
        }
    }

    pub fn finalize_region_alignment(&self, reference_tid: u32, reference_rid: u32) -> bool {
        unsafe {
            crate::region_time_jobs::hirari_region_finalize_alignment(
                host(self),
                reference_tid,
                reference_rid,
            )
        }
    }

    pub fn quantize_region_sync_group(
        &self,
        tid: u32,
        rid: u32,
        strength: f32,
        grid_beats: f64,
        swing: f32,
    ) -> bool {
        unsafe {
            crate::region_time_jobs::hirari_region_quantize_sync_group(
                host(self),
                tid,
                rid,
                strength,
                grid_beats,
                swing,
            )
        }
    }

    pub fn quantize_region_sync_group_groove(
        &self,
        tid: u32,
        rid: u32,
        strength: f32,
        grid_beats: f64,
        groove_points: &[crate::audio_quantizer::HirariAudioQuantizerGroovePoint],
        groove_length_beats: f64,
    ) -> bool {
        unsafe {
            crate::region_time_jobs::hirari_region_quantize_sync_group_groove(
                host(self),
                tid,
                rid,
                strength,
                grid_beats,
                groove_points.as_ptr(),
                groove_points.len(),
                groove_length_beats,
            )
        }
    }

    pub fn quantize_region_sync_group_hitpoints(
        &self,
        tid: u32,
        rid: u32,
        strength: f32,
        grid_beats: f64,
        swing: f32,
        hitpoints: &[u64],
    ) -> bool {
        unsafe {
            crate::region_time_jobs::hirari_region_quantize_sync_group_hitpoints(
                host(self),
                tid,
                rid,
                strength,
                grid_beats,
                swing,
                hitpoints.as_ptr(),
                hitpoints.len(),
            )
        }
    }

    pub fn set_expression_map(
        &self,
        tid: u32,
        packed: Vec<u32>,
        json: String,
        articulation_id: u32,
    ) -> bool {
        unsafe {
            crate::expression_map_edit_host::hirari_expression_map_edit_set(
                host(self),
                tid,
                packed.as_ptr(),
                packed.len(),
                bytes(&json),
                json.len(),
                articulation_id,
                self.undo_state() as *mut c_void,
                self.log_state() as *const c_void,
            )
        }
    }

    fn set_region_scalar(&self, tid: u32, rid: u32, field: i32, a: f32, b: f32) -> bool {
        unsafe { region_edit_host::hirari_region_edit_scalar(host(self), tid, rid, field, a, b) }
    }

}
