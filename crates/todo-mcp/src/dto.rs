//! The shared wire vocabulary: the server-local mirrors of
//! the domain's node and vocabulary types that every tool cluster
//! translates through — the vocabulary enums ([`vocab`], re-exported
//! here), [`ReferenceDto`], [`TaskDto`], [`EpicDto`], [`DecisionDto`],
//! [`DocDto`], [`WaveDto`], [`HandoverDto`], [`HandoverRowDto`],
//! [`RepoDto`] and [`DeferredDto`] — the pieces the listing and mutation
//! clusters also consume, so the node mirrors have one home instead of
//! per-cluster copies.
//!
//! Server-local on purpose (§2): no `schemars` dependency reaches the
//! domain, so the outputSchema a client sees is generated here, from
//! mirrors. Named fields in the domain's declaration order (D14 — the
//! wire matches the domain's canonical spelling, the same vocabulary
//! the store's goldens pin); ids, timestamps and dates are `String`s
//! in their canonical spellings (`slug:U7`, the 30-byte RFC 3339 form,
//! `YYYY-MM-DD`), formats stated in the field docs; the vocabulary
//! enums mirror the domain's variant-for-variant with the same
//! `snake_case` wire spellings, so the outputSchema enumerates the
//! closed sets a client sees.
//!
//! Field docs are single-line throughout: they become the schema's
//! property descriptions verbatim (t33's rule — a multi-line comment
//! would carry its line breaks into the wire bytes). The same rule
//! holds for each struct's own doc, which the outputSchema carries as
//! its `description` (rmcp strips top-level titles and descriptions
//! from *input* schemas only, `handler/server/common.rs`).
//!
//! The scalar vocabulary enums ([`vocab`]) are `#[schemars(inline)]`:
//! their schemas reach every use site inline (never a `$defs` entry),
//! where the schema module's flatten post-pass renders them in the flat
//! idiom — the presentation t88 pinned. The tagged [`HandoverScopeDto`]
//! stays a definition, its shape not an enum-of-consts.

mod vocab;

pub(crate) use vocab::{
    ConfidenceDto, DecisionStatusDto, HandoverScopeDto, PriorityDto, ReferenceKindDto, SizeDto,
    StatusDto, TaskKindDto,
};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use todo_domain::{Decision, DeferredSummary, Doc, Epic, Handover, Reference, Repo, Task, Wave};

/// The input mirror of one `{kind, target, note?}` reference entry (§3, D10) — the shape an add or update's `references` parameter takes, converted per entry through the domain's validating constructor.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReferenceParam {
    /// The reference kind: tracker, url, doc, spec, file or other.
    pub kind: ReferenceKindDto,
    /// The target string, including any `#anchor` suffix on doc-kind references.
    pub target: String,
    /// The optional human note.
    pub note: Option<String>,
}

/// The wire mirror of one `{kind, target, note?}` reference entry (§3, D10), in the domain's field order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct ReferenceDto {
    /// The reference kind: tracker, url, doc, spec, file or other.
    pub kind: ReferenceKindDto,
    /// The target string, including any `#anchor` suffix on doc-kind references.
    pub target: String,
    /// The optional human note.
    pub note: Option<String>,
}

impl From<&Reference> for ReferenceDto {
    fn from(reference: &Reference) -> Self {
        Self {
            kind: reference.kind().into(),
            target: reference.target().to_owned(),
            note: reference.note().map(str::to_owned),
        }
    }
}

/// The wire mirror of a task node (§3): every field, in the domain's declaration order, ids and timestamps in their canonical spellings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct TaskDto {
    /// The task's id, e.g. `camera:U7`.
    pub id: String,
    /// The slug of the repository this task belongs to.
    pub repo: String,
    /// The parent epic's id — the parent edge of the tree (§5.1).
    pub epic: String,
    /// The id of the wave this task belongs to (D32), or null — at most one, a grouping field and not an edge.
    pub wave: Option<String>,
    /// What kind of work this records: task, gate, finding or debt.
    pub kind: TaskKindDto,
    /// Short human title.
    pub title: String,
    /// Longer prose body.
    pub body: String,
    /// Lifecycle status: open, in_work, blocked, deferred, closed or wontfix.
    pub status: StatusDto,
    /// The method that will prove it done — required at creation.
    pub verify: Option<String>,
    /// What was actually run and seen — required to reach closed.
    pub evidence: Option<String>,
    /// Why it is stuck or postponed — required to reach blocked and deferred.
    pub note: Option<String>,
    /// External references (D10), canonically sorted by (kind, target, note).
    pub references: Vec<ReferenceDto>,
    /// Agent-set triage metadata (D11) — display-only, never an ordering input.
    pub priority: Option<PriorityDto>,
    /// Optional until-date (D9), pure metadata — `YYYY-MM-DD`.
    pub until: Option<String>,
    /// Creation time — RFC 3339 UTC with the nine-digit fraction, e.g. `2026-10-01T08:10:00.000000000Z`.
    pub created: String,
    /// Last mutation time — RFC 3339 UTC with the nine-digit fraction.
    pub updated: String,
}

impl From<&Task> for TaskDto {
    fn from(task: &Task) -> Self {
        Self {
            id: task.id.to_string(),
            repo: task.repo.to_string(),
            epic: task.epic.to_string(),
            wave: task.wave.as_ref().map(ToString::to_string),
            kind: task.kind.into(),
            title: task.title.clone(),
            body: task.body.clone(),
            status: task.status.into(),
            verify: task.verify.clone(),
            evidence: task.evidence.clone(),
            note: task.note.clone(),
            references: task.references.iter().map(ReferenceDto::from).collect(),
            priority: task.priority.map(PriorityDto::from),
            until: task.until.as_ref().map(|date| date.as_str().to_owned()),
            created: task.created.as_str().to_owned(),
            updated: task.updated.as_str().to_owned(),
        }
    }
}

/// `task_update`'s success payload (§15, D24): the task's state — [`TaskDto`] flattened in, byte-identical when the two rewards lines are absent — plus the closure's reward line and, on a trigger, the reflection question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct TaskUpdateDto {
    /// The task's state, every field in the TaskDto shape.
    #[serde(flatten)]
    pub task: TaskDto,
    /// The closure's reward line, e.g. `reward: 25 coffee (M × high). root total: 1234 coffee.` — present only when the closure granted a reward on a rewards-enabled root (§15).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reward: Option<String>,
    /// The reflection question — present only when a trigger fired on this closure (§15): a milestone epic's completion, or the root total crossing reflect_every from below.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reflection: Option<String>,
}

impl TaskUpdateDto {
    /// The task's state plus the closure's two optional lines (§15):
    /// `None` on both is every non-granting call, and the payload
    /// then serializes exactly the TaskDto's bytes. The two are
    /// skipped when absent rather than spelled `null` — the one
    /// deliberate departure from these DTOs' explicit-null
    /// discipline — because §15's fence pins the inert root's
    /// closure response byte-exact to the pre-E13 shape, and a
    /// `null` spelling would move it.
    pub(crate) fn from_task(
        task: &Task,
        reward: Option<String>,
        reflection: Option<String>,
    ) -> Self {
        Self {
            task: TaskDto::from(task),
            reward,
            reflection,
        }
    }
}

/// The wire mirror of an epic node (§3): every field, in the domain's declaration order, ids as canonical `String`s.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct EpicDto {
    /// The epic's id, e.g. `camera:E1`.
    pub id: String,
    /// The slug of the repository this epic belongs to.
    pub repo: String,
    /// Short human title.
    pub title: String,
    /// Longer prose description.
    pub description: String,
    /// Lifecycle status: open, in_work, blocked, deferred, closed or wontfix.
    pub status: StatusDto,
    /// External references (D10), canonically sorted by (kind, target, note).
    pub references: Vec<ReferenceDto>,
}

impl From<&Epic> for EpicDto {
    fn from(epic: &Epic) -> Self {
        Self {
            id: epic.id.to_string(),
            repo: epic.repo.to_string(),
            title: epic.title.clone(),
            description: epic.description.clone(),
            status: epic.status.into(),
            references: epic.references.iter().map(ReferenceDto::from).collect(),
        }
    }
}

/// The wire mirror of a wave node (§3, D32): every field, in the domain's declaration order — a wave carries no timestamps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct WaveDto {
    /// The wave's id, e.g. `camera:W2`.
    pub id: String,
    /// The slug of the repository this wave belongs to.
    pub repo: String,
    /// Short human title.
    pub title: String,
    /// Longer prose description.
    pub description: String,
    /// Descriptive lifecycle status: open, in_work, blocked, deferred, closed or wontfix — never a gate on task actionability.
    pub status: StatusDto,
    /// External references (D10), canonically sorted by (kind, target, note).
    pub references: Vec<ReferenceDto>,
}

impl From<&Wave> for WaveDto {
    fn from(wave: &Wave) -> Self {
        Self {
            id: wave.id.to_string(),
            repo: wave.repo.to_string(),
            title: wave.title.clone(),
            description: wave.description.clone(),
            status: wave.status.into(),
            references: wave.references.iter().map(ReferenceDto::from).collect(),
        }
    }
}

/// The wire mirror of a handover node (§3, D33): every field, in the domain's declaration order — the scope as `{kind,id}`, the creation instant as RFC 3339, and no references field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct HandoverDto {
    /// The handover's id, e.g. `camera:H4`.
    pub id: String,
    /// The slug of the repository this handover belongs to.
    pub repo: String,
    /// The epic or wave this recording is about — a validated reference.
    pub scope: HandoverScopeDto,
    /// Where the session worked: branch, commit and toolchain state.
    pub workspace: String,
    /// What landed in the session.
    pub landed: String,
    /// The next step a cold session should take.
    pub next_step: String,
    /// What waits on the user.
    pub blocked_on: String,
    /// What the session did not verify.
    pub unverified: String,
    /// Creation time — RFC 3339 UTC with the nine-digit fraction.
    pub created: String,
}

impl From<&Handover> for HandoverDto {
    fn from(handover: &Handover) -> Self {
        Self {
            id: handover.id.to_string(),
            repo: handover.repo.to_string(),
            scope: HandoverScopeDto::from(&handover.scope),
            workspace: handover.workspace.clone(),
            landed: handover.landed.clone(),
            next_step: handover.next_step.clone(),
            blocked_on: handover.blocked_on.clone(),
            unverified: handover.unverified.clone(),
            created: handover.created.as_str().to_owned(),
        }
    }
}

/// One `handover_list` row (§6, D33): the recording's id, its scope and its creation instant — the shape an agent shows when a scope's history is chosen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct HandoverRowDto {
    /// The handover's id, e.g. `camera:H4`.
    pub id: String,
    /// The epic or wave this recording is about.
    pub scope: HandoverScopeDto,
    /// Creation time — RFC 3339 UTC with the nine-digit fraction.
    pub created: String,
}

impl From<&Handover> for HandoverRowDto {
    fn from(handover: &Handover) -> Self {
        Self {
            id: handover.id.to_string(),
            scope: HandoverScopeDto::from(&handover.scope),
            created: handover.created.as_str().to_owned(),
        }
    }
}

/// The wire mirror of a decision dossier (§3, D10): every field, in the domain's declaration order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct DecisionDto {
    /// The decision's id, e.g. `camera:D3`.
    pub id: String,
    /// The slug of the repository this decision belongs to.
    pub repo: String,
    /// Short human title.
    pub title: String,
    /// Lifecycle status: open, signed or superseded.
    pub status: DecisionStatusDto,
    /// The options the user chooses between, in authoring order.
    pub options: Vec<String>,
    /// The proposer's recommendation among the options.
    pub recommendation: Option<String>,
    /// How it was resolved — required to reach signed or superseded.
    pub resolution: Option<String>,
    /// Proposer confidence at drafting time: low, medium or high.
    pub confidence: ConfidenceDto,
    /// External references (D10), canonically sorted by (kind, target, note).
    pub references: Vec<ReferenceDto>,
    /// Creation time — RFC 3339 UTC with the nine-digit fraction.
    pub created: String,
    /// Last mutation time — RFC 3339 UTC with the nine-digit fraction.
    pub updated: String,
}

impl From<&Decision> for DecisionDto {
    fn from(decision: &Decision) -> Self {
        Self {
            id: decision.id.to_string(),
            repo: decision.repo.to_string(),
            title: decision.title.clone(),
            status: decision.status.into(),
            options: decision.options.clone(),
            recommendation: decision.recommendation.clone(),
            resolution: decision.resolution.clone(),
            confidence: decision.confidence.into(),
            references: decision.references.iter().map(ReferenceDto::from).collect(),
            created: decision.created.as_str().to_owned(),
            updated: decision.updated.as_str().to_owned(),
        }
    }
}

/// The wire mirror of a doc node (§3, D10): every field, in the domain's declaration order, ids and timestamps in their canonical spellings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct DocDto {
    /// The doc's id, e.g. `camera:S1`.
    pub id: String,
    /// The slug of the repository this doc belongs to.
    pub repo: String,
    /// Short human title.
    pub title: String,
    /// The mutable file path of the prose body.
    pub path: String,
    /// The document's version — an opaque string the document itself declares.
    pub version: String,
    /// External references (D10), canonically sorted by (kind, target, note).
    pub references: Vec<ReferenceDto>,
    /// Registration time — RFC 3339 UTC with the nine-digit fraction.
    pub created: String,
    /// Last mutation time — RFC 3339 UTC with the nine-digit fraction.
    pub updated: String,
}

impl From<&Doc> for DocDto {
    fn from(doc: &Doc) -> Self {
        Self {
            id: doc.id.to_string(),
            repo: doc.repo.to_string(),
            title: doc.title.clone(),
            path: doc.path.clone(),
            version: doc.version.clone(),
            references: doc.references.iter().map(ReferenceDto::from).collect(),
            created: doc.created.as_str().to_owned(),
            updated: doc.updated.as_str().to_owned(),
        }
    }
}

/// The wire mirror of a repo node (§7) — field-for-field `repo_register`'s answer shape (`RepoRegistered`, registry.rs), an acknowledged duplication: the write tool's answer stays in its cluster file, and a consolidation, if one ever happens, is a later task's call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct RepoDto {
    /// The repository's stable slug key.
    pub slug: String,
    /// The repository's display name.
    pub name: String,
    /// The filesystem path of the checkout.
    pub path: String,
    /// When the repository was registered — RFC 3339 UTC with the nine-digit fraction.
    pub registered_at: String,
}

impl From<&Repo> for RepoDto {
    fn from(repo: &Repo) -> Self {
        Self {
            slug: repo.slug.to_string(),
            name: repo.name.clone(),
            path: repo.path.clone(),
            registered_at: repo.registered_at.as_str().to_owned(),
        }
    }
}

/// The wire mirror of the deferred summary (§5.2's D9 amendment): how many deferred tasks the queried scope holds and how many are worth revisiting now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct DeferredDto {
    /// Deferred tasks in the queried scope.
    pub total: u64,
    /// Of those, the tasks whose every predecessor — their own until-target edges and their epic's decision gates — is finished.
    pub ready: u64,
}

impl From<DeferredSummary> for DeferredDto {
    fn from(deferred: DeferredSummary) -> Self {
        Self {
            total: deferred.total,
            ready: deferred.ready,
        }
    }
}
