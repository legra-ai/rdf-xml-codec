//! The allocations one reader hands to the next.

use crate::document::DocumentBuffers;
use crate::tokenizer::TokenizerBuffers;

/// The buffers of a finished, failed or abandoned reader, for reading
/// another document with [`RdfXmlReader::with_buffers`].
///
/// Reading many small documents this way allocates the input buffer once
/// and expands the names the documents share once. No state of the previous
/// document remains: its base, language, prefixes, entities, `rdf:ID`
/// values, blank node scope and literals are dropped when the buffers are
/// taken. An expanded name is reused only where the next document binds its
/// prefix to the same namespace.
///
/// The buffers hold no source, so a pool of them keeps no file open. They
/// retain at most the memory budget of the reader they came from and about
/// 5 KiB of element state. A reader with a smaller budget releases what
/// exceeds it.
///
/// [`RdfXmlReader::with_buffers`]: crate::RdfXmlReader::with_buffers
#[derive(Default)]
pub struct ReaderBuffers {
    pub(crate) tokenizer: TokenizerBuffers,
    pub(crate) document: DocumentBuffers,
}

impl ReaderBuffers {
    /// Buffers that no reader has used yet.
    pub fn new() -> Self {
        Self::default()
    }
}

impl std::fmt::Debug for ReaderBuffers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReaderBuffers").finish_non_exhaustive()
    }
}
