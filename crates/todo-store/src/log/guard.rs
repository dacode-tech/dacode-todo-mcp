//! §4.3's mutation-time divergence guard: the append path's pre-flight
//! checks.
//!
//! An append checks the log before writing: the path must still name the
//! inode the handle holds and its length must be the committed length,
//! so a rename-replace, an in-place truncation or an external append is
//! refused as [`StoreError::CorruptStore`] with nothing written. That
//! refusal is session-fatal too — the graph already holds the mutation —
//! and the caller reopens exactly as after a failed append. A same-length
//! in-place edit is the accepted residual: detecting it needs a digest
//! chain, a future format decision.

use std::fs;

use crate::error::{StoreError, io_error};

/// The io-fault context of the pre-append identity/length check: the
/// guard itself could not inspect the log it is about to extend.
const CONTEXT_CHECK_LOG: &str = "check the event log before appending";

/// The mutation-time divergence detail: the path no longer names the
/// inode the append handle holds (a rename-replace under the writer).
const DETAIL_LOG_REPLACED: &str = "the event log was replaced out of band: the path no \
     longer names the inode the append handle holds; nothing was appended (reopen the store)";

impl super::JsonlStore {
    /// §4.3's mutation-time divergence guard: the log at `path` must be
    /// the inode the append handle holds — on Unix by `dev`/`ino` — and
    /// its length must be the committed length, on every platform.
    ///
    /// A rename-replace leaves the handle on the orphaned inode; an
    /// in-place truncate or an external append moves the length. Either
    /// is [`StoreError::CorruptStore`] with no offset and nothing
    /// written, naming the external change without a path. The caller
    /// already applied the mutation, so this is session-fatal like a
    /// failed append (see the engine's module docs). On a platform
    /// without `dev`/`ino` only the length check runs: an equal-length
    /// replacement is undetected there, a Windows port extends the
    /// identity half (D28 gates only that target).
    pub(super) fn check_log_before_append(&self) -> Result<(), StoreError> {
        let path_metadata =
            fs::metadata(&self.path).map_err(|error| io_error(CONTEXT_CHECK_LOG, &error))?;
        let handle_metadata = self
            .file
            .metadata()
            .map_err(|error| io_error(CONTEXT_CHECK_LOG, &error))?;
        if !same_file(&path_metadata, &handle_metadata) {
            return Err(StoreError::CorruptStore {
                offset: None,
                detail: DETAIL_LOG_REPLACED.to_owned(),
            });
        }
        if path_metadata.len() != self.committed_len {
            return Err(StoreError::CorruptStore {
                offset: None,
                detail: format!(
                    "the event log changed out of band: its length is {} bytes, the writer \
                     committed {}; nothing was appended (reopen the store)",
                    path_metadata.len(),
                    self.committed_len
                ),
            });
        }
        Ok(())
    }
}

/// Whether two metadata handles name the same file. The Unix answer is
/// the kernel's own identity (`dev` plus `ino`); without it only the
/// length check runs, so an equal-length replacement is undetected on
/// that platform (see the guard above).
#[cfg(unix)]
fn same_file(left: &fs::Metadata, right: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    left.dev() == right.dev() && left.ino() == right.ino()
}

/// The identity check on a platform without `dev`/`ino`: the length
/// check alone. A Windows port extends this (D28 gates only that
/// target).
#[cfg(not(unix))]
fn same_file(_left: &fs::Metadata, _right: &fs::Metadata) -> bool {
    true
}
