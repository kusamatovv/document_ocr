use core::fmt::Debug;

use bytes::Bytes;

use crate::{DocumentOcrFuture, Recognition};

/// The engine port that recognizes one document image.
///
/// The server implements this port over the bundled recognition service or a
/// stub; a tool depends only on the asynchronous interface and never owns a
/// runtime, a process or an HTTP client.
pub trait DocumentRecognizer: Send + Sync + Debug {
    /// Recognizes one image.
    ///
    /// # Errors
    ///
    /// Returns [`crate::DocumentOcrError`] when the image cannot be processed
    /// or the engine is unavailable.
    fn recognize(&self, image: Bytes) -> DocumentOcrFuture<'_, Recognition>;
}
