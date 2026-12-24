/// Failure while recognizing a document image.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[expect(
    clippy::exhaustive_enums,
    reason = "public enum is intentionally closed"
)]
pub enum DocumentOcrError {
    /// An empty image was submitted for recognition.
    #[error("изображение пустое")]
    EmptyImage,
    /// The service failed or is unavailable.
    #[error("{0}")]
    Recognition(String),
}

impl From<String> for DocumentOcrError {
    fn from(message: String) -> Self {
        Self::Recognition(message)
    }
}

impl From<&str> for DocumentOcrError {
    fn from(message: &str) -> Self {
        Self::Recognition(message.to_owned())
    }
}
