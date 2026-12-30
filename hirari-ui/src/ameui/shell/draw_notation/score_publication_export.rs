
impl HirariAmeApp {
    /// Exports the current notation window as a PNG (batch 429,
    /// AmeUI #124): the same follow-playhead window `draw_notation`
    /// paints, rendered offscreen at 1280x520 logical at 2x (see the
    /// export test) through `ame_ui::render_canvas_offscreen`, then
    /// written with `save_png_rgba`.
    /// Document title used on printed score PDFs: the saved project's
    /// file stem (without the dirty marker), else the untitled session
    /// name, falling back to "Hirari score".
    fn score_pdf_document_title(&self) -> String {
        let name = self
            .project_path
            .borrow()
            .as_deref()
            .and_then(|path| std::path::Path::new(path).file_stem())
            .map(|stem| stem.to_string_lossy().into_owned())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| self.untitled_project_name.get().to_owned());
        let name = name.trim().trim_end_matches('*').trim().to_owned();
        if name.is_empty() {
            "Hirari score".to_owned()
        } else {
            name
        }
    }

    /// Printed score metadata from Core (batch 1146): a custom title
    /// overrides the derived project name; optional subtitle and
    /// composer print on the first page and the composer becomes the
    /// PDF author.
    pub(in crate::ameui) fn score_pdf_publication_metadata(&self) -> (String, String, String) {
        let mut title = String::new();
        let mut subtitle = String::new();
        let mut composer = String::new();
        if let Some(core) = &self.core {
            if let Ok(value) =
                serde_json::from_str::<serde_json::Value>(&core.score_publication_json())
            {
                title = value
                    .get("title")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                subtitle = value
                    .get("subtitle")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                composer = value
                    .get("composer")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
            }
        }
        (title, subtitle, composer)
    }

    pub(in crate::ameui) fn score_pdf_publication_fields(&self) -> (String, String, String) {
        let (title, subtitle, composer) = self.score_pdf_publication_metadata();
        let title = if title.is_empty() {
            self.score_pdf_document_title()
        } else {
            title
        };
        (title, subtitle, composer)
    }

    pub(in crate::ameui) fn export_score_png(&self, path: &std::path::Path) -> Result<(), String> {
        let image = self.render_score_image(NOTATION_EXPORT_SCALE)?;
        ame_ui::save_png_rgba(image.width(), image.height(), image.as_raw(), path)
    }

    /// Exports the current notation window as a print-ready PDF
    /// (batch 540): the same offscreen painter at 3x, embedded as a
    /// FlateDecode RGB image on an A4 landscape page. This is a raster
    /// print export of the current window, not vector engraving
    /// (declared).
    pub(in crate::ameui) fn export_score_pdf(&self, path: &std::path::Path) -> Result<(), String> {
        let image = self.render_score_image(NOTATION_PDF_EXPORT_SCALE)?;
        let paper = notation_pdf_paper(notation_view_snapshot().pdf_paper);
        let (title, subtitle, composer) = self.score_pdf_publication_fields();
        let bytes = score_pdf_bytes_multi_paper_with_publication(
            &[(image.width(), image.height(), image.as_raw())],
            paper,
            &title,
            &subtitle,
            &composer,
        )?;
        std::fs::write(path, bytes).map_err(|error| format!("PDF write failed: {error}"))
    }

}
