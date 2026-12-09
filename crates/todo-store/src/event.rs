//! The persisted event schema of spec §4.1: every graph mutation is one
//! JSON line, and this module defines those lines.
//!
//! The domain hands the persisted shape to this crate (`graph/drafts.rs`:
//! "the persisted shape is the store's (§4.1)"), so the shapes here are
//! the format the golden files pin and that t13's inspector reads. Three
//! rules decided them:
//!
//! - **One kind per domain mutation, 1:1.** The graph-mutation
//!   variants of [`Event`] mirror [`Graph`](todo_domain::Graph)'s mutating
//!   API exactly. There is no `task_reparent` kind —
//!   [`Graph::reparent_task`](todo_domain::Graph::reparent_task) is sugar
//!   over `update_task`, and [`TaskPatch::epic`] carries it — and no
//!   single-task delete, because the domain has none: a task leaves the
//!   graph only through the epic-delete cascade. §15's two rewards kinds
//!   (`reward_grant`, `reward_reflect`) are the deliberate exception:
//!   they mutate no graph state — they are the audit trail the totals
//!   derive from — so replay applies them as no-ops and the census
//!   counts them like any other line.
//! - **Flat, internally tagged lines.** `{"kind":"task_add",…}` reads in
//!   an editor, which §4's human-auditability requirement asks for. Field
//!   order is declaration order (the codec's contract) and every variant
//!   carries its `ts` first.
//! - **The line is the audit record.** `ts` is the audit instant and is
//!   always caller-passed (§8: nothing below the binary layer reads a
//!   wall clock). On an add it equals the node's `created` by
//!   construction; on the mutations whose node carries no timestamp of
//!   its own — `repo_set_path`/`repo_set_name`, and every `epic_*`
//!   event, because a [`Repo`] and an [`Epic`] have no `updated` field
//!   (§3) — the event's `ts` *is* the audit trail of the change.
//!
//! Patches are DTOs, not closures. The domain's `update_*` methods take a
//! closure over the node, which can rewrite anything, `created` included;
//! the persisted surface cannot. [`TaskPatch`] and its sibling patch
//! DTOs omit `id` and `repo` (identity is not patchable) and `created` and
//! `updated` (node history is not rewritable — `updated` is the event's
//! `ts`), so a log line can only change what a client meant to change.
//! [`apply_task_patch`] and its siblings are the one place a DTO becomes
//! a node mutation: the live append path and replay both go through them,
//! so the two cannot drift.
//!
//! [`BlocksEdgeDto`] mirrors [`BlocksEdge`]'s three variants for the
//! reason the domain enum has three: a forbidden topology — a task
//! blocking an epic, an epic source, a decision target — is not
//! representable in the log either, and the conversions both ways are
//! total.
//!
//! A patch field is `Option<Option<T>>` where the node's own field is
//! `Option<T>`: the outer option is "this patch does not touch it", the
//! inner one the value, so clearing a field is expressible (`Some(None)`)
//! and distinct from leaving it alone (`None`). On the wire that is RFC
//! 7386's reading — absent keeps, `null` clears, a value replaces — and it
//! needs both halves of the mechanism: `skip_serializing_if` so an
//! untouched field is absent rather than `null`, and
//! [`double_option`](patch::double_option) so a `null` that *is* there reads
//! back as `Some(None)`. Serde's derived `Option<Option<T>>` collapses the
//! two, and a patch that silently loses a clear is a replay that ends
//! somewhere other than the session did.
//!
//! The module has three parts: this file is the log-line schema; [`patch`]
//! holds the patch DTOs and the appliers; [`replay`] holds replay and its
//! fault.

mod patch;
mod replay;

pub use patch::{
    DecisionPatch, DocPatch, EpicPatch, TaskPatch, WavePatch, apply_decision_patch,
    apply_doc_patch, apply_epic_patch, apply_task_patch, apply_wave_patch,
};
pub use replay::{ReplayFault, replay_step};

use serde::{Deserialize, Serialize};

use todo_domain::{
    BlocksEdge, Decision, DecisionId, Doc, DocId, Epic, EpicId, Handover, Repo, Reward, Size, Task,
    TaskId, Timestamp, Wave, WaveId,
};

use crate::FORMAT_VERSION;

/// The log's first line: the format version every reader checks before it
/// replays anything (§4's versioning requirement — a format change is a
/// migration with a version header, never an in-place edit of meaning).
///
/// `deny_unknown_fields` is f14's landing (U10's split): deserialize-only,
/// so no golden moves, and the registry and snapshot documents are the
/// precedent — an unknown field at the *current* version can only be
/// damage, while a header from a newer version is the migration question
/// [`crate::codec::VersionProbe`]'s ordering reports it as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LogHeader {
    /// The [`FORMAT_VERSION`] this log was written with.
    pub(crate) format_version: u32,
}

impl LogHeader {
    /// The header a writer of the current format starts a log with.
    pub(crate) fn current() -> Self {
        Self {
            format_version: FORMAT_VERSION,
        }
    }
}

/// One line of the event log: a single graph mutation, in the shape the
/// golden files pin.
///
/// The wire spelling of a variant is its `kind` tag — [`Event::kind`]
/// returns it — and every variant's first field is the audit instant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    /// The log's seed: the repository this store holds. Always the first
    /// event; replay starts from [`Graph::new`](todo_domain::Graph::new)
    /// over it and rejects a second one.
    RepoRegister {
        /// The audit instant — `repo`'s registration time.
        ts: Timestamp,
        /// The registered repository, in full.
        repo: Repo,
    },
    /// An epic the graph allocated: the stored node, id included.
    EpicAdd {
        /// The audit instant. An epic carries no timestamps (§3), so
        /// this line is the record of when it was added.
        ts: Timestamp,
        /// The allocated epic.
        epic: Epic,
    },
    /// A task the graph allocated: the stored node, id included.
    TaskAdd {
        /// The audit instant — the task's `created` by construction.
        ts: Timestamp,
        /// The allocated task.
        task: Task,
    },
    /// A decision the graph allocated: the stored node, id included.
    DecisionAdd {
        /// The audit instant — the decision's `created` by construction.
        ts: Timestamp,
        /// The allocated decision.
        decision: Decision,
    },
    /// A document the graph registered: the stored node, id included.
    DocRegister {
        /// The audit instant — the doc's `created` by construction.
        ts: Timestamp,
        /// The registered doc.
        doc: Doc,
    },
    /// A wave the graph allocated: the stored node, id included (D32).
    WaveAdd {
        /// The audit instant. A wave carries no timestamps (§3), so
        /// this line is the record of when it was added.
        ts: Timestamp,
        /// The allocated wave.
        wave: Wave,
    },
    /// A handover the graph allocated: the stored node, id included
    /// (D33). One line per recording; the node's `created` is the audit
    /// instant by construction.
    HandoverAdd {
        /// The audit instant — the handover's `created` by construction.
        ts: Timestamp,
        /// The allocated handover.
        handover: Handover,
    },
    /// An epic patched in place.
    EpicUpdate {
        /// The audit instant. An epic has no `updated` field (§3), so
        /// this line is the only record of when it changed.
        ts: Timestamp,
        /// The epic being patched.
        id: EpicId,
        /// The fields it changes.
        patch: EpicPatch,
    },
    /// A task patched in place; the node's `updated` becomes `ts`.
    TaskUpdate {
        /// The audit instant, and the task's new `updated`.
        ts: Timestamp,
        /// The task being patched.
        id: TaskId,
        /// The fields it changes.
        patch: TaskPatch,
    },
    /// A wave patched in place (D32).
    WaveUpdate {
        /// The audit instant. A wave carries no timestamps (§3), so
        /// this line is the only record of when it changed.
        ts: Timestamp,
        /// The wave being patched.
        id: WaveId,
        /// The fields it changes.
        patch: WavePatch,
    },
    /// A decision patched in place; the node's `updated` becomes `ts`.
    DecisionUpdate {
        /// The audit instant, and the decision's new `updated`.
        ts: Timestamp,
        /// The decision being patched.
        id: DecisionId,
        /// The fields it changes.
        patch: DecisionPatch,
    },
    /// A doc patched in place; the node's `updated` becomes `ts`.
    ///
    /// The doc's `path` is not patchable here — it moves through
    /// [`Event::DocSetPath`], §6/D10's separately audited verb.
    DocUpdate {
        /// The audit instant, and the doc's new `updated`.
        ts: Timestamp,
        /// The doc being patched.
        id: DocId,
        /// The fields it changes.
        patch: DocPatch,
    },
    /// A doc's body moved (§6, D10): audited as its own verb, so a
    /// citation's address change is visible in the log on its own line.
    DocSetPath {
        /// The audit instant, and the doc's new `updated`.
        ts: Timestamp,
        /// The doc that moved.
        id: DocId,
        /// Its new path.
        path: String,
    },
    /// A checkout moved (§7): the slug is the key, the path an attribute.
    RepoSetPath {
        /// The audit instant. A [`Repo`] has no `updated` field (§3), so
        /// this line is the only record of when the path changed.
        ts: Timestamp,
        /// The new filesystem path of the checkout.
        path: String,
    },
    /// The repo's display name changed (§7).
    RepoSetName {
        /// The audit instant — the only record of when the name changed.
        ts: Timestamp,
        /// The new display name.
        name: String,
    },
    /// An epic deleted, and with it every task that could not survive it
    /// (§5.1: no orphans, ever). Replay re-runs the domain cascade, so
    /// the log records the intent and the domain decides the extent.
    ///
    /// The cascade burns the deleted tasks' numbers (§3: counters only
    /// move up), which is what makes the gaps in a later `task_add`
    /// meaningful — and what [`ReplayFault::NonSequential`] protects.
    EpicDelete {
        /// The audit instant.
        ts: Timestamp,
        /// The epic being deleted.
        id: EpicId,
    },
    /// A `blocks` edge added (§5.1), cycle-checked at write time.
    BlocksLink {
        /// The audit instant.
        ts: Timestamp,
        /// The edge, in one of the three shapes §5.1/D2 allow.
        edge: BlocksEdgeDto,
    },
    /// A `blocks` edge removed. Unlinking an absent edge changes nothing
    /// and is not an error, mirroring
    /// [`Graph::unlink_blocks`](todo_domain::Graph::unlink_blocks).
    BlocksUnlink {
        /// The audit instant.
        ts: Timestamp,
        /// The edge being removed.
        edge: BlocksEdgeDto,
    },
    /// A `relates` annotation added between two tasks (§5.1). The pair is
    /// undirected, so `(a, b)` and `(b, a)` are one annotation.
    RelatesLink {
        /// The audit instant.
        ts: Timestamp,
        /// One end of the pair.
        a: TaskId,
        /// The other end.
        b: TaskId,
    },
    /// A `relates` annotation removed. Removing an absent annotation
    /// changes nothing and is not an error, mirroring
    /// [`Graph::unlink_relates`](todo_domain::Graph::unlink_relates).
    RelatesUnlink {
        /// The audit instant.
        ts: Timestamp,
        /// One end of the pair.
        a: TaskId,
        /// The other end of the pair.
        b: TaskId,
    },
    /// A reward granted at a task's closure (§15, D23): the amount and
    /// the inputs the arithmetic actually applied, taken from the
    /// domain's computed [`Reward`] — the single source, never
    /// re-derived. Mutates no graph state: the line is the audit record
    /// the per-root totals derive from, so replay applies it as a no-op.
    RewardGrant {
        /// The audit instant — the closure's own `ts`.
        ts: Timestamp,
        /// The task whose closure granted.
        task: TaskId,
        /// The granted amount, in the config's currency units.
        amount: u64,
        /// The size whose base cost was applied — the reported actual,
        /// or the config's default bucket when the closure reported
        /// none.
        size: Size,
        /// The priority percent applied (100 when the task carries no
        /// priority).
        priority_pct: u64,
        /// The kind percent applied.
        kind_pct: u64,
    },
    /// A reflection logged (§15, D23): the closing agent's verbatim
    /// answer, the trigger that asked, and the derived totals at the
    /// moment the answer landed. The server never interprets an answer
    /// — the answers are the experiment's data — and neither does the
    /// store: the line records what it was handed. Mutates no graph
    /// state; replay applies it as a no-op.
    RewardReflect {
        /// The audit instant — the answer's.
        ts: Timestamp,
        /// The verbatim answer, as given.
        answer: String,
        /// Why the question was asked.
        trigger: ReflectionTrigger,
        /// The root's accumulated total at the moment.
        root_total: u64,
        /// This repo's accumulated total at the moment.
        repo_total: u64,
    },
}

impl Event {
    /// The `kind` tag this event serializes with — the log's stable
    /// spelling of the mutation, e.g. `"task_add"`.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::RepoRegister { .. } => "repo_register",
            Self::EpicAdd { .. } => "epic_add",
            Self::TaskAdd { .. } => "task_add",
            Self::DecisionAdd { .. } => "decision_add",
            Self::DocRegister { .. } => "doc_register",
            Self::WaveAdd { .. } => "wave_add",
            Self::HandoverAdd { .. } => "handover_add",
            Self::EpicUpdate { .. } => "epic_update",
            Self::TaskUpdate { .. } => "task_update",
            Self::WaveUpdate { .. } => "wave_update",
            Self::DecisionUpdate { .. } => "decision_update",
            Self::DocUpdate { .. } => "doc_update",
            Self::DocSetPath { .. } => "doc_set_path",
            Self::RepoSetPath { .. } => "repo_set_path",
            Self::RepoSetName { .. } => "repo_set_name",
            Self::EpicDelete { .. } => "epic_delete",
            Self::BlocksLink { .. } => "blocks_link",
            Self::BlocksUnlink { .. } => "blocks_unlink",
            Self::RelatesLink { .. } => "relates_link",
            Self::RelatesUnlink { .. } => "relates_unlink",
            Self::RewardGrant { .. } => "reward_grant",
            Self::RewardReflect { .. } => "reward_reflect",
        }
    }

    /// §15's reward event: the fields are the domain's computed
    /// [`Reward`] verbatim — the single source, never re-derived — plus
    /// the task the closure granted on.
    pub(crate) fn reward_grant(ts: Timestamp, task: TaskId, granted: &Reward) -> Self {
        Self::RewardGrant {
            ts,
            task,
            amount: granted.amount,
            size: granted.size,
            priority_pct: granted.priority_pct,
            kind_pct: granted.kind_pct,
        }
    }

    /// The audit instant this event carries. Total: every variant has
    /// one, and it is the log's only time source (§8).
    pub fn ts(&self) -> &Timestamp {
        match self {
            Self::RepoRegister { ts, .. }
            | Self::EpicAdd { ts, .. }
            | Self::TaskAdd { ts, .. }
            | Self::DecisionAdd { ts, .. }
            | Self::DocRegister { ts, .. }
            | Self::WaveAdd { ts, .. }
            | Self::HandoverAdd { ts, .. }
            | Self::EpicUpdate { ts, .. }
            | Self::TaskUpdate { ts, .. }
            | Self::WaveUpdate { ts, .. }
            | Self::DecisionUpdate { ts, .. }
            | Self::DocUpdate { ts, .. }
            | Self::DocSetPath { ts, .. }
            | Self::RepoSetPath { ts, .. }
            | Self::RepoSetName { ts, .. }
            | Self::EpicDelete { ts, .. }
            | Self::BlocksLink { ts, .. }
            | Self::BlocksUnlink { ts, .. }
            | Self::RelatesLink { ts, .. }
            | Self::RelatesUnlink { ts, .. }
            | Self::RewardGrant { ts, .. }
            | Self::RewardReflect { ts, .. } => ts,
        }
    }
}

/// Why a reflection was asked (§15, D23): the two triggers — a
/// milestone epic's closure, or the root's accumulated total crossing
/// the config's `reflect_every`. The detection is the caller's (the
/// closure response carries the question); this is the record of what
/// was asked, in the shape the log spells it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "trigger", rename_all = "snake_case")]
pub enum ReflectionTrigger {
    /// A milestone epic's closure asked.
    EpicClosure {
        /// The epic whose closure asked.
        epic: EpicId,
    },
    /// The root's accumulated total crossed `reflect_every`. The
    /// crossing's numbers are the event's sibling totals fields; the
    /// threshold itself is the config's, not the line's.
    Threshold,
}

/// A `blocks` edge as the log spells it: the three endpoint combinations
/// §5.1/D2 allow, so a forbidden topology cannot appear in a log any more
/// than it can be constructed in memory. Conversions to and from
/// [`BlocksEdge`] are total in both directions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "snake_case")]
pub enum BlocksEdgeDto {
    /// A task holding back another task.
    TaskToTask {
        /// The blocking task.
        from: TaskId,
        /// The task held back.
        to: TaskId,
    },
    /// A decision gating a task (D10).
    DecisionToTask {
        /// The gating decision.
        from: DecisionId,
        /// The task it holds back.
        to: TaskId,
    },
    /// A decision gating an epic, and so all work under it (D10).
    DecisionToEpic {
        /// The gating decision.
        from: DecisionId,
        /// The epic it holds back.
        to: EpicId,
    },
}

impl From<BlocksEdge> for BlocksEdgeDto {
    fn from(edge: BlocksEdge) -> Self {
        match edge {
            BlocksEdge::TaskToTask { from, to } => Self::TaskToTask { from, to },
            BlocksEdge::DecisionToTask { from, to } => Self::DecisionToTask { from, to },
            BlocksEdge::DecisionToEpic { from, to } => Self::DecisionToEpic { from, to },
        }
    }
}

impl From<BlocksEdgeDto> for BlocksEdge {
    fn from(edge: BlocksEdgeDto) -> Self {
        match edge {
            BlocksEdgeDto::TaskToTask { from, to } => Self::TaskToTask { from, to },
            BlocksEdgeDto::DecisionToTask { from, to } => Self::DecisionToTask { from, to },
            BlocksEdgeDto::DecisionToEpic { from, to } => Self::DecisionToEpic { from, to },
        }
    }
}
