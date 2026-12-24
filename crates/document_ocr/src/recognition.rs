use serde::{Deserialize, Serialize};

/// Recognized fields of one document.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recognition {
    /// Recognized document type, when the engine is confident.
    #[serde(default)]
    pub doc_type: Option<String>,
    /// Recognized fields in reading order.
    #[serde(default)]
    pub fields: Vec<RecognitionField>,
}

/// One recognized field.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecognitionField {
    /// Internal field name.
    #[serde(default)]
    pub name: String,
    /// Human-readable field label.
    #[serde(default)]
    pub display: String,
    /// Recognized value.
    #[serde(default)]
    pub value: Option<String>,
}
