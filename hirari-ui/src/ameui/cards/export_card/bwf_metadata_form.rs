#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::ameui) struct BwfMetadataForm {
    pub description: String,
    pub originator: String,
    pub originator_reference: String,
    pub origination_date: String,
    pub origination_time: String,
    pub coding_history: String,
}

impl BwfMetadataForm {
    pub(in crate::ameui) fn payload_json(&self) -> String {
        serde_json::json!({
            "bext": {
                "description": self.description.trim(),
                "originator": self.originator.trim(),
                "originator_reference": self.originator_reference.trim(),
                "origination_date": self.origination_date.trim(),
                "origination_time": self.origination_time.trim(),
                "time_reference_samples": 0,
                "coding_history": self.coding_history.trim(),
            }
        })
        .to_string()
    }
}
