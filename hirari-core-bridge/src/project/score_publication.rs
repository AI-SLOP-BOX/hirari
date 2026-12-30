//! Printed score publication metadata: optional custom title, subtitle and
//! composer lines printed on score PDFs in place of the derived file name.

use serde::{Deserialize, Serialize};

pub const MAX_SCORE_PUBLICATION_FIELD_CHARS: usize = 80;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScorePublicationDocument {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subtitle: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub composer: String,
}

impl ScorePublicationDocument {
    pub fn is_empty(&self) -> bool {
        self.title.is_empty() && self.subtitle.is_empty() && self.composer.is_empty()
    }

    fn valid_field(value: &str) -> bool {
        value.chars().count() <= MAX_SCORE_PUBLICATION_FIELD_CHARS
            && !value.chars().any(char::is_control)
    }

    pub fn validate(&self) -> bool {
        Self::valid_field(&self.title)
            && Self::valid_field(&self.subtitle)
            && Self::valid_field(&self.composer)
    }

    /// Trims all three fields and refuses overlong or control-character text.
    pub fn normalized(title: &str, subtitle: &str, composer: &str) -> Option<Self> {
        let document = Self {
            title: title.trim().to_owned(),
            subtitle: subtitle.trim().to_owned(),
            composer: composer.trim().to_owned(),
        };
        document.validate().then_some(document)
    }
}
