//! §4.1/§4.3's replay: log bytes into the graph they describe.
//!
//! The header gate, the line splitter every read path shares, and the
//! snapshot-aware apply walk. The live mechanics — creation, the append
//! discipline, the header migration — stay in the parent module.

use std::path::Path;

use todo_domain::{Graph, RepoSlug};

use crate::FORMAT_VERSION;
use crate::codec::{VersionProbe, from_bytes, is_readable};
use crate::error::StoreError;
use crate::event::{Event, LogHeader, replay_step};
use crate::layout::snapshot_path_for;
use crate::snapshot::{SnapshotDocument, load_snapshot};

use super::{
    DETAIL_BAD_EVENT, DETAIL_BAD_HEADER, DETAIL_BAD_SEED, DETAIL_EMPTY_LOG, DETAIL_NO_EVENTS,
    DETAIL_TORN_LINE, LINE_FEED, corrupt, prefixed,
};

/// Replays log bytes into the graph they describe (§4.1): the header, the
/// seed, then — when a snapshot sits beside the log — the restored graph
/// plus only the tail after the snapshot's `log_offset` (§4.3: "replay
/// reads the latest snapshot, then the log tail after it"); without one,
/// every event in order. Returns the graph and the header's **declared**
/// version, so a write-capable caller can migrate a predecessor header
/// (§15) while the lock-free readers gate the header through the same
/// check and only decline the migration.
///
/// The whole log is read into one buffer and split once: at §4.1's scale —
/// 10^3 to 10^5 nodes — the buffer is the cheaper machinery, and holding
/// every byte in one place is what lets a line's offset be absolute rather
/// than relative to whatever a streaming reader had buffered. A snapshot
/// narrows what has to be *applied*, not what has to be read: the offset
/// checks below need the covered bytes to prove the boundary.
///
/// The order of the header's own checks is deliberate — probe, version,
/// strict parse, terminator (see [`VersionProbe`], and `check_header`) —
/// so a log written by a newer build reports
/// [`StoreError::VersionMismatch`] even when its header line is the only
/// thing in the file or carries fields this build has never seen: that
/// is a migration question (§4), not corruption. The predecessor version
/// is the one accepted reading (§15's strict superset); anything older
/// is damage this build never wrote and reports as the mismatch. The
/// log's checks all run before the snapshot is consulted, so a log that
/// is itself malformed reports its own fault at its own offset even when
/// a snapshot exists.
pub(crate) fn replay(path: &Path, bytes: &[u8]) -> Result<(Graph, u32), StoreError> {
    let mut lines = LineSplit::new(bytes);

    let Some(header) = lines.next() else {
        return Err(corrupt(0, DETAIL_EMPTY_LOG));
    };
    let declared_version = check_header(&header)?;

    let Some(seed) = lines.next() else {
        return Err(corrupt(0, DETAIL_NO_EVENTS));
    };
    let event = parse_line(&seed)?;
    let Event::RepoRegister { repo, .. } = &event else {
        return Err(corrupt(
            seed.offset,
            format!("{DETAIL_BAD_SEED}{}", event.kind()),
        ));
    };
    // `parse_line` committed the seed, so it is terminated: the seed's
    // end is the first byte a snapshot may cover, and the first byte a
    // tail may start at.
    let seed_end = seed.offset + seed.bytes.len() + 1;

    let graph = match load_snapshot(&snapshot_path_for(path))? {
        None => {
            let mut graph = Graph::new(repo.clone());
            for line in lines {
                let event = parse_line(&line)?;
                replay_step(&mut graph, &event)
                    .map_err(|fault| corrupt(line.offset, fault.to_string()))?;
            }
            graph
        }
        Some(document) => replay_from_snapshot(document, &repo.slug, seed_end, bytes, lines)?,
    };
    Ok((graph, declared_version))
}

/// §4.3's replay over a snapshot: the document reconciles itself against
/// the log (slug and the three offset checks, all in `snapshot/reconcile.rs`), is
/// restored to a graph, and only the uncovered tail is applied. The
/// covered region `[seed_end, log_offset)` is skipped without being
/// parsed: the snapshot *is* its record, and what a compaction dropped
/// from the log stays dropped (§4.1's truncation bounds both replay and
/// retention — the `snapshot` module docs state the reading).
fn replay_from_snapshot(
    document: SnapshotDocument,
    seed_slug: &RepoSlug,
    seed_end: usize,
    bytes: &[u8],
    lines: LineSplit<'_>,
) -> Result<Graph, StoreError> {
    let offset = document.reconcile_with_log(seed_slug, seed_end, bytes.len() as u64, bytes)?;
    let mut graph = document.restore()?;
    for line in lines {
        if line.offset < offset {
            continue;
        }
        let event = parse_line(&line)?;
        replay_step(&mut graph, &event).map_err(|fault| corrupt(line.offset, fault.to_string()))?;
    }
    Ok(graph)
}

/// Checks the header line: probe, version, strict parse, committed
/// (terminated) — [`VersionProbe`]'s ordering, the registry's and the
/// snapshot's own, and the lock-free reads' gate (`reader.rs`), so one
/// log answers one way on every read path. Returns the declared
/// version. The lenient probe is
/// what lets a header from a *newer* format report
/// [`StoreError::VersionMismatch`] even when it carries fields this
/// build has never seen: that is a migration question (§4), not
/// corruption. The predecessor version is the one other accepted
/// reading (§4's strict superset — a v2 log replays identically, and
/// the write-capable open migrates its header in place); anything older
/// is a version this build never wrote and reports as the mismatch. The
/// strict [`LogHeader`] parse then rejects an unknown field at any
/// readable version, which is f14's damage — `deny_unknown_fields`
/// with the registry and snapshot documents as the precedent.
pub(crate) fn check_header(line: &LogLine<'_>) -> Result<u32, StoreError> {
    let probe: VersionProbe = from_bytes(line.bytes)
        .map_err(|error| corrupt(line.offset, prefixed(DETAIL_BAD_HEADER, &error)))?;
    if !is_readable(probe.format_version) {
        return Err(StoreError::VersionMismatch {
            found: probe.format_version,
            expected: FORMAT_VERSION,
        });
    }
    let _: LogHeader = from_bytes(line.bytes)
        .map_err(|error| corrupt(line.offset, prefixed(DETAIL_BAD_HEADER, &error)))?;
    if !line.terminated {
        return Err(corrupt(line.offset, DETAIL_TORN_LINE));
    }
    Ok(probe.format_version)
}

/// Reads one event line: the torn-tail check first (§4.3 — an
/// unterminated last line was never committed, whatever its bytes parse
/// to), then the parse.
fn parse_line(line: &LogLine<'_>) -> Result<Event, StoreError> {
    if !line.terminated {
        return Err(corrupt(line.offset, DETAIL_TORN_LINE));
    }
    from_bytes(line.bytes).map_err(|error| corrupt(line.offset, prefixed(DETAIL_BAD_EVENT, &error)))
}

/// One line of a log: its absolute byte offset, its bytes without the
/// terminator, and whether the terminator was there.
pub(crate) struct LogLine<'a> {
    /// Where the line starts in the file — the offset a repair truncates
    /// from (§4.3).
    pub(crate) offset: usize,
    /// The line's own bytes, terminator excluded.
    pub(crate) bytes: &'a [u8],
    /// Whether an LF followed them. `false` means the write was torn.
    pub(crate) terminated: bool,
}

/// Splits log bytes into [`LogLine`]s in file order.
///
/// The offset arithmetic lives here and nowhere else: a line reports the
/// position the splitter itself had consumed when it reached it, so the
/// offsets in §4.3's errors cannot drift from the split that produced
/// them.
pub(crate) struct LineSplit<'a> {
    /// The bytes not yet split.
    rest: &'a [u8],
    /// How many bytes of the input the yielded lines accounted for.
    consumed: usize,
}

impl<'a> LineSplit<'a> {
    /// A splitter over a whole log.
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self {
            rest: bytes,
            consumed: 0,
        }
    }
}

impl<'a> Iterator for LineSplit<'a> {
    type Item = LogLine<'a>;

    fn next(&mut self) -> Option<LogLine<'a>> {
        if self.rest.is_empty() {
            return None;
        }
        let (bytes, terminated) = match self.rest.iter().position(|byte| *byte == LINE_FEED) {
            Some(index) => {
                let (line, tail) = self.rest.split_at(index);
                // `tail` begins at the newline the position just found, so
                // the prefix is there by construction; `unwrap_or_default`
                // keeps the drop total rather than asserting it.
                self.rest = tail.strip_prefix(&[LINE_FEED]).unwrap_or_default();
                (line, true)
            }
            None => {
                let line = self.rest;
                self.rest = &[];
                (line, false)
            }
        };
        let line = LogLine {
            offset: self.consumed,
            bytes,
            terminated,
        };
        self.consumed += bytes.len() + usize::from(terminated);
        Some(line)
    }
}
