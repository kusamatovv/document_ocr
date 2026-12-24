#![doc = include_str!("../README.md")]

/// The common document recognition failure.
mod error;
/// The boxed future returned by the recognition port.
mod future;
/// The engine port that recognizes one document image.
mod port;
/// Recognized document data.
mod recognition;
/// RussianDocsOCR service supervision and its HTTP transport.
mod transport;

pub use error::DocumentOcrError;
pub use future::DocumentOcrFuture;
pub use port::DocumentRecognizer;
pub use recognition::{Recognition, RecognitionField};
pub use transport::DocumentOcrTransport;
