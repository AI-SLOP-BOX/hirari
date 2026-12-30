impl HirariCore {
    fn valid_score_breaks(breaks: &[f64]) -> bool {
        breaks.len() <= 1024
            && breaks.iter().all(|beat| beat.is_finite() && *beat >= 0.0)
            && breaks
                .windows(2)
                .all(|pair| pair[0] + 1.0e-6 < pair[1])
    }

    pub(crate) fn score_system_breaks_snapshot(&self) -> Vec<f64> {
        self.score_system_breaks
            .lock()
            .map(|breaks| breaks.clone())
            .unwrap_or_default()
    }

    pub(crate) fn restore_score_system_breaks(&self, breaks: Vec<f64>) -> bool {
        let mut breaks = breaks;
        if !breaks.iter().all(|beat| beat.is_finite() && *beat >= 0.0) || breaks.len() > 1024 {
            return false;
        }
        breaks.sort_by(f64::total_cmp);
        breaks.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);
        let Ok(mut current) = self.score_system_breaks.lock() else {
            return false;
        };
        *current = breaks;
        true
    }

    pub(crate) fn clear_score_system_breaks(&self) {
        if let Ok(mut breaks) = self.score_system_breaks.lock() {
            breaks.clear();
        }
    }

    /// Explicit publication system breaks as JSON: `{ok, breaks: [beats]}`.
    pub fn score_system_breaks_json(&self) -> String {
        let breaks = self.score_system_breaks_snapshot();
        serde_json::json!({ "ok": true, "breaks": breaks }).to_string()
    }

    /// Inserts a manual score-PDF system break at `beat` (snapped by the
    /// caller to a barline). Duplicate positions within 1e-6 are idempotent.
    pub fn add_score_system_break(&self, beat: f64) -> bool {
        if !beat.is_finite() || beat < 0.0 || beat > 1.0e9 {
            return false;
        }
        let Ok(mut breaks) = self.score_system_breaks.lock() else {
            return false;
        };
        if breaks.iter().any(|existing| (*existing - beat).abs() < 1.0e-6) {
            return true;
        }
        if breaks.len() >= 1024 {
            return false;
        }
        breaks.push(beat);
        breaks.sort_by(f64::total_cmp);
        true
    }

    /// Removes the manual system break nearest `beat` within 1e-4 beats.
    pub fn remove_score_system_break(&self, beat: f64) -> bool {
        if !beat.is_finite() || beat < 0.0 {
            return false;
        }
        let Ok(mut breaks) = self.score_system_breaks.lock() else {
            return false;
        };
        let Some((index, _)) = breaks
            .iter()
            .enumerate()
            .map(|(index, existing)| (index, (*existing - beat).abs()))
            .filter(|(_, distance)| *distance <= 1.0e-4)
            .min_by(|a, b| a.1.total_cmp(&b.1))
        else {
            return false;
        };
        breaks.remove(index);
        true
    }
}

impl HirariCore {
    pub(crate) fn score_page_breaks_snapshot(&self) -> Vec<f64> {
        self.score_page_breaks
            .lock()
            .map(|breaks| breaks.clone())
            .unwrap_or_default()
    }

    pub(crate) fn restore_score_page_breaks(&self, breaks: Vec<f64>) -> bool {
        let mut breaks = breaks;
        if !breaks.iter().all(|beat| beat.is_finite() && *beat >= 0.0) || breaks.len() > 1024 {
            return false;
        }
        breaks.sort_by(f64::total_cmp);
        breaks.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);
        let Ok(mut current) = self.score_page_breaks.lock() else {
            return false;
        };
        *current = breaks;
        true
    }

    pub(crate) fn clear_score_page_breaks(&self) {
        if let Ok(mut breaks) = self.score_page_breaks.lock() {
            breaks.clear();
        }
    }

    pub fn score_page_breaks_json(&self) -> String {
        let breaks = self.score_page_breaks_snapshot();
        serde_json::json!({ "ok": true, "breaks": breaks }).to_string()
    }

    pub fn add_score_page_break(&self, beat: f64) -> bool {
        if !beat.is_finite() || beat < 0.0 || beat > 1.0e9 {
            return false;
        }
        let Ok(mut breaks) = self.score_page_breaks.lock() else {
            return false;
        };
        if breaks
            .iter()
            .any(|existing| (*existing - beat).abs() < 1.0e-6)
        {
            return true;
        }
        if breaks.len() >= 1024 {
            return false;
        }
        breaks.push(beat);
        breaks.sort_by(f64::total_cmp);
        true
    }

    pub fn remove_score_page_break(&self, beat: f64) -> bool {
        if !beat.is_finite() || beat < 0.0 {
            return false;
        }
        let Ok(mut breaks) = self.score_page_breaks.lock() else {
            return false;
        };
        let Some((index, _)) = breaks
            .iter()
            .enumerate()
            .map(|(index, existing)| (index, (*existing - beat).abs()))
            .filter(|(_, distance)| *distance <= 1.0e-4)
            .min_by(|a, b| a.1.total_cmp(&b.1))
        else {
            return false;
        };
        breaks.remove(index);
        true
    }
}
