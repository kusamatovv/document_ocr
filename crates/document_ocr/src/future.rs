use core::future::Future;
use core::pin::Pin;

use crate::DocumentOcrError;

/// Boxed send future returned by [`crate::DocumentRecognizer`].
pub type DocumentOcrFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, DocumentOcrError>> + Send + 'a>>;
