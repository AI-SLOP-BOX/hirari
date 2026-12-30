impl HirariCore {
    pub(crate) fn score_publication_snapshot(
        &self,
    ) -> crate::score_publication::ScorePublicationDocument {
        self.score_publication
            .lock()
            .map(|document| document.clone())
            .unwrap_or_default()
    }

    pub(crate) fn restore_score_publication(
        &self,
        document: crate::score_publication::ScorePublicationDocument,
    ) -> bool {
        if !document.validate() {
            return false;
        }
        let Ok(mut current) = self.score_publication.lock() else {
            return false;
        };
        *current = document;
        true
    }

    pub(crate) fn clear_score_publication(&self) {
        if let Ok(mut document) = self.score_publication.lock() {
            *document = crate::score_publication::ScorePublicationDocument::default();
        }
    }

    /// Printed score metadata as JSON: `{ok, title, subtitle, composer}`.
    /// Empty fields fall back to the project-derived title and omit the
    /// subtitle/composer line on the PDF.
    pub fn score_publication_json(&self) -> String {
        let document = self.score_publication_snapshot();
        serde_json::json!({
            "ok": true,
            "title": document.title,
            "subtitle": document.subtitle,
            "composer": document.composer,
        })
        .to_string()
    }

    /// Sets the printed score title, subtitle and composer. Fields are
    /// trimmed and capped at 80 characters without control characters;
    /// invalid input leaves the stored metadata unchanged.
    pub fn set_score_publication(&self, title: &str, subtitle: &str, composer: &str) -> bool {
        let Some(document) =
            crate::score_publication::ScorePublicationDocument::normalized(title, subtitle, composer)
        else {
            return false;
        };
        let Ok(mut current) = self.score_publication.lock() else {
            return false;
        };
        *current = document;
        true
    }
}
