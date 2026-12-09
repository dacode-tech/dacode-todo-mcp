//! Replay beside the event schema: apply one logged line onto the seeded
//! graph, and the fault a log raises when it contradicts itself.

use std::fmt;

use todo_domain::{DomainError, Graph};

use super::Event;
use super::patch::{
    apply_decision_patch, apply_doc_patch, apply_epic_patch, apply_task_patch, apply_wave_patch,
};

/// Why an event could not be replayed onto a graph.
///
/// Every case means the log contradicts itself: a live append allocates
/// ids through the graph and validates before it writes, so no log this
/// crate wrote can hold one. A reader turns a fault into §6.1's
/// `corrupt_store` carrying the offending line's byte offset — §4.3
/// leaves no automatic repair path, so the report is all there is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayFault {
    /// The domain rejected the event: a failed validation, a duplicate
    /// id, an unknown parent, a `blocks` cycle.
    Domain(DomainError),
    /// An add-event's id is not the next number of its kind. A lower
    /// number was already burned — §3's never-reuse rule survives an
    /// epic-delete cascade, which drops nodes but never lowers a counter
    /// — and a higher one skipped allocation.
    NonSequential {
        /// The id the event carries.
        id: String,
        /// The number the graph would have issued next.
        expected: u64,
    },
    /// A `repo_register` event that is not the log's first: the seed
    /// appears exactly once, because it is what the graph is built from.
    DuplicateSeed {
        /// The slug being registered a second time.
        slug: String,
    },
}

impl fmt::Display for ReplayFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Domain(error) => write!(f, "the log contradicts itself: {error}"),
            Self::NonSequential { id, expected } => write!(
                f,
                "the log adds {id}, but the next number of its kind is {expected}: \
                 numbers are never reissued and never skipped (§3)"
            ),
            Self::DuplicateSeed { slug } => write!(
                f,
                "the log registers {slug} twice: repo_register is the seed and appears once, \
                 as the first event"
            ),
        }
    }
}

impl std::error::Error for ReplayFault {}

/// Applies one replayed event to a graph whose seed has already been
/// read (§4.1: load replays the log into the graph).
///
/// This is the same path [`crate::JsonlStore::open_log`] walks, exposed for a
/// reader that works over events rather than over a store handle — t13's
/// inspector dumping or verifying a log line by line. The seed event
/// itself is not applied here: it builds the graph the caller passes in,
/// and a second one is [`ReplayFault::DuplicateSeed`].
///
/// Adds go through the domain's explicit-id inserts and are checked
/// against the counters first ([`ReplayFault::NonSequential`]); every
/// other event is the domain mutation the live append path made, so a
/// replayed log and the session that wrote it end in equal graphs.
pub fn replay_step(graph: &mut Graph, event: &Event) -> Result<(), ReplayFault> {
    match event {
        Event::RepoRegister { repo, .. } => Err(ReplayFault::DuplicateSeed {
            slug: repo.slug.to_string(),
        }),
        Event::EpicAdd { epic, .. } => {
            expect_sequential(graph.counters().epic(), &epic.id, epic.id.number())?;
            graph.insert_epic(epic.clone()).map_err(ReplayFault::Domain)
        }
        Event::TaskAdd { task, .. } => {
            expect_sequential(graph.counters().task(), &task.id, task.id.number())?;
            graph.insert_task(task.clone()).map_err(ReplayFault::Domain)
        }
        Event::DecisionAdd { decision, .. } => {
            expect_sequential(
                graph.counters().decision(),
                &decision.id,
                decision.id.number(),
            )?;
            graph
                .insert_decision(decision.clone())
                .map_err(ReplayFault::Domain)
        }
        Event::DocRegister { doc, .. } => {
            expect_sequential(graph.counters().doc(), &doc.id, doc.id.number())?;
            graph.insert_doc(doc.clone()).map_err(ReplayFault::Domain)
        }
        Event::WaveAdd { wave, .. } => {
            expect_sequential(graph.counters().wave(), &wave.id, wave.id.number())?;
            graph.insert_wave(wave.clone()).map_err(ReplayFault::Domain)
        }
        Event::HandoverAdd { handover, .. } => {
            expect_sequential(
                graph.counters().handover(),
                &handover.id,
                handover.id.number(),
            )?;
            graph
                .insert_handover(handover.clone())
                .map_err(ReplayFault::Domain)
        }
        // An epic carries no timestamps (§3), so `update_epic` takes no
        // `at` and the event's `ts` is the audit record alone. A wave is
        // the same shape (D32).
        Event::WaveUpdate { id, patch, .. } => graph
            .update_wave(id.clone(), |wave| apply_wave_patch(wave, patch))
            .map_err(ReplayFault::Domain)
            .map(|_| ()),
        Event::EpicUpdate { id, patch, .. } => graph
            .update_epic(id.clone(), |epic| apply_epic_patch(epic, patch))
            .map_err(ReplayFault::Domain)
            .map(|_| ()),
        Event::TaskUpdate { ts, id, patch } => graph
            .update_task(id.clone(), ts.clone(), |task| apply_task_patch(task, patch))
            .map_err(ReplayFault::Domain)
            .map(|_| ()),
        Event::DecisionUpdate { ts, id, patch } => graph
            .update_decision(id.clone(), ts.clone(), |decision| {
                apply_decision_patch(decision, patch)
            })
            .map_err(ReplayFault::Domain)
            .map(|_| ()),
        Event::DocUpdate { ts, id, patch } => graph
            .update_doc(id.clone(), ts.clone(), |doc| apply_doc_patch(doc, patch))
            .map_err(ReplayFault::Domain)
            .map(|_| ()),
        Event::DocSetPath { ts, id, path } => graph
            .update_doc(id.clone(), ts.clone(), |doc| doc.path = path.clone())
            .map_err(ReplayFault::Domain)
            .map(|_| ()),
        Event::RepoSetPath { path, .. } => {
            graph.set_repo_path(path.clone());
            Ok(())
        }
        Event::RepoSetName { name, .. } => {
            graph.set_repo_name(name.clone());
            Ok(())
        }
        Event::EpicDelete { id, .. } => graph
            .delete_epic(id.clone())
            .map_err(ReplayFault::Domain)
            .map(|_| ()),
        Event::BlocksLink { edge, .. } => graph
            .link_blocks(edge.clone().into())
            .map_err(ReplayFault::Domain),
        Event::BlocksUnlink { edge, .. } => graph
            .unlink_blocks(edge.clone().into())
            .map_err(ReplayFault::Domain),
        Event::RelatesLink { a, b, .. } => graph
            .link_relates(a.clone(), b.clone())
            .map_err(ReplayFault::Domain),
        Event::RelatesUnlink { a, b, .. } => graph
            .unlink_relates(a.clone(), b.clone())
            .map_err(ReplayFault::Domain),
        // §15's rewards kinds mutate no graph state — the lines are the
        // audit trail the totals derive from — so replay's graph is
        // exactly what the session's was with or without them.
        Event::RewardGrant { .. } | Event::RewardReflect { .. } => Ok(()),
    }
}

/// §3's never-reuse rule on the replay path: an add-event's number must
/// be the next one of its kind, because the session that wrote it
/// allocated it through the graph. `counter` is the highest number issued
/// so far, `0` when none has been.
fn expect_sequential(counter: u64, id: &impl fmt::Display, number: u64) -> Result<(), ReplayFault> {
    let expected = counter.saturating_add(1);
    if number == expected {
        return Ok(());
    }
    Err(ReplayFault::NonSequential {
        id: id.to_string(),
        expected,
    })
}
