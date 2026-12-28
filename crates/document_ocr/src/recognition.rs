use serde::{Deserialize, Serialize};

/// Recognized fields of one document.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Recognition {
    /// Recognized document type, when the engine is confident.
    #[serde(default)]
    pub doc_type: Option<String>,
    /// Recognized fields in reading order.
    #[serde(default)]
    pub fields: Vec<RecognitionField>,
}

/// One recognized field.
///
/// `PartialEq` without `Eq`: `confidence` is a float, so equality is
/// approximate by nature and cannot promise reflexivity for every value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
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
    /// Engine confidence for this field, when the engine reported one.
    ///
    /// `None` means the engine supplied no confidence for the field
    /// (for example a synthetic field no detection box owns); it is
    /// "unknown", never zero and never a fabricated score.
    #[serde(default)]
    pub confidence: Option<f64>,
}
