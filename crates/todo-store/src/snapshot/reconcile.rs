//! The snapshot↔log cross-checks (U119's split out of the snapshot's
//! home file): [`SnapshotDocument::reconcile_with_log`] and the detail
//! constants its faults carry. They locate a disagreement *between* the
//! document and the log — no byte position, the numbers in the detail —
//! so they sit beside the document's format unit rather than in it.

use todo_domain::RepoSlug;

use crate::error::StoreError;

use super::{LINE_FEED, SnapshotDocument, unpositioned};

impl SnapshotDocument {
    /// Cross-checks this document against the log it claims to snapshot,
    /// and returns the validated `log_offset` as a `usize` — the byte the
    /// log's uncovered tail starts at (§4.3's replay: the snapshot, then
    /// the log tail after it).
    ///
    /// The checks run in a fixed order and each is a named
    /// [`StoreError::CorruptStore`]:
    ///
    /// - **slug** — against `seed_slug`, the log's `repo_register` seed.
    ///   Slugs only, never the whole repo node: the seed holds the repo
    ///   *as registered* while `repo_set_path`/`repo_set_name` mutate the
    ///   node, so a whole-node comparison false-positives on any store
    ///   that ever moved (§7).
    /// - **`log_offset <= log.len()`** — the covered region cannot exceed
    ///   the log that holds it. This is also `compact`'s one named crash
    ///   window, between the log's rename and the snapshot's re-base (the
    ///   (3)–(4) row of [`crate::Store::compact`]'s table): the short log
    ///   beside the covering snapshot, whose `log_offset` still points at
    ///   the old full log's end, lands here — named rather than silently
    ///   wrong, and recoverable because that snapshot holds the whole
    ///   graph.
    /// - **`log_offset >= seed_end`** — the seed builds the graph's scope
    ///   before the document is consulted, so it is never the snapshot's
    ///   to cover.
    /// - **line boundary** — `log[log_offset - 1]` must be an LF, for
    ///   every offset including the log's end, so an EOF that is not a
    ///   committed line's end is rejected too: a torn tail must surface
    ///   as the torn line it is, never hide behind an empty tail.
    ///
    /// All four report `offset: None`: they locate a disagreement
    /// *between* two files, not a position inside one where a repair
    /// would truncate (t9's convention — a semantic fault has no byte
    /// position), and the numbers ride in the detail instead.
    pub(crate) fn reconcile_with_log(
        &self,
        seed_slug: &RepoSlug,
        seed_end: usize,
        log_len: u64,
        log: &[u8],
    ) -> Result<usize, StoreError> {
        if &self.repo.slug != seed_slug {
            return Err(unpositioned(format!(
                "{DETAIL_SLUG}{}, but the log's seed registers {seed_slug}",
                self.repo.slug
            )));
        }
        let log_offset = self.log_offset;
        if log_offset > log_len {
            return Err(unpositioned(format!(
                "{DETAIL_BEYOND}: {log_offset} > {log_len} bytes"
            )));
        }
        // Lossless by the check above: the offset is at most the log's
        // own length.
        let offset = log_offset as usize;
        if offset < seed_end {
            return Err(unpositioned(format!(
                "{DETAIL_SEED}: {offset} < the seed's end at {seed_end}"
            )));
        }
        if log.get(offset - 1) != Some(&LINE_FEED) {
            return Err(unpositioned(format!(
                "{DETAIL_BOUNDARY}: no line ends at {offset}"
            )));
        }
        Ok(offset)
    }
}

/// The snapshot↔log cross-check details, pinned by
/// `tests/snapshot/corrupt.rs`: deterministic, informative, and never
/// carrying a host path — a slug is an id, not a path (§7).
const DETAIL_SLUG: &str = "the snapshot holds repo ";
const DETAIL_BEYOND: &str = "the snapshot's log_offset is beyond the log's end";
const DETAIL_SEED: &str = "the snapshot's log_offset does not cover the log's seed";
const DETAIL_BOUNDARY: &str = "the snapshot's log_offset does not land on a line boundary";
