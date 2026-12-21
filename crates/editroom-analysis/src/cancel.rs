//! Cooperative cancellation for the blocking provider calls.
//!
//! The app's search and caption workers run whisper/tagger children on
//! background threads. Before this token existed a cancelled job could only
//! be noticed between assets: a child already running stayed alive until
//! `analysis.whisperTimeoutSecs` (default 300 s) expired. [`CancelToken`] is
//! a cloneable "stop now" flag handed into the blocking call
//! ([`crate::provider::Provider::transcribe_with_cancel`],
//! [`crate::tags::Tagger::tag_with_cancel`],
//! [`crate::store::TranscriptStore::transcribe_with_cancel`]): the child
//! wait loop polls it every 5 ms and ends the child's whole process group
//! (Unix) / process tree (Windows) with the same helper the timeout uses, so
//! a cancelled child is gone within milliseconds.
//!
//! The loopback HTTP tagger read loop polls the token every 50 ms alongside
//! its total timeout budget, so a stalled endpoint is cancelled too. Not
//! covered by the token: provider construction (`WhisperCli::new` probing
//! `<program> --help` is already bounded to 3 s per candidate).
//!
//! Same limitation as the timeout path: the stdout/stderr reader threads are
//! not joined, so a grandchild that escaped the process group (or a pipe it
//! keeps inherited and open) can keep a reader thread resident until that
//! pipe closes; the worker thread and the killed child are not blocked on it.
//!
//! No behaviour switch lives here: a token only does something when the
//! caller that owns the worker cancels it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A cloneable cancellation flag shared by a caller and a worker blocked in
/// a provider call. Once [`CancelToken::cancel`] is called every clone
/// reports [`CancelToken::is_cancelled`]; cancelling is idempotent and a
/// token that is never cancelled costs one atomic load per poll.
#[derive(Clone, Debug, Default)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
}

impl CancelToken {
    /// A fresh, live token.
    #[must_use]
    pub fn new() -> Self {
        CancelToken::default()
    }

    /// Asks every holder to stop: a running child is killed and the call
    /// returns [`crate::AnalysisError::Cancelled`]. Idempotent.
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    /// Whether [`CancelToken::cancel`] has been called on any clone.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}
