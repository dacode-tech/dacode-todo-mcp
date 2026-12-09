//! The persisted patch surface beside the event schema: the five patch
//! DTOs and the one place a DTO becomes a node mutation, shared by the
//! live append path and by replay.
//!
//! The wire convention is JSON Merge Patch's (RFC 7386): an absent field
//! is untouched, a `null` clears an optional one, a value replaces the
//! field whole. `id` and `repo` are deliberately absent — identity is not
//! patchable — and so are `created` and `updated`: node history is not
//! rewritable through the persisted surface, where `updated` is the
//! event's `ts`.

use serde::{Deserialize, Deserializer, Serialize};

use todo_domain::{
    Confidence, Date, Decision, DecisionStatus, Doc, Epic, EpicId, Priority, References, Status,
    Task, TaskKind, Wave, WaveId,
};

/// The patchable fields of a [`Task`].
///
/// The wire convention is JSON Merge Patch's (RFC 7386), and it is the
/// same on all five DTOs: an **absent** field is untouched, a **`null`**
/// clears an optional one, a **value** replaces the field whole. Every
/// `None` is therefore skipped on serialization, so an update line reads
/// as the delta it is — §4's human-auditability requirement — and a no-op
/// patch is `"patch":{}`.
///
/// Deliberately absent: `id` and `repo` (identity is not patchable),
/// `created` and `updated` (node history is not rewritable through the
/// persisted surface — `updated` is the event's `ts`). The domain's
/// closure API can still set `created`; the log and the wire cannot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskPatch {
    /// A new title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// A new body.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// A new task kind.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<TaskKind>,
    /// A new status; the closure discipline (§3) is checked over the
    /// result, so `closed` without evidence is rejected.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    /// A new `verify` method, or `null` to clear it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub verify: Option<Option<String>>,
    /// New closure evidence, or `null` to clear it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub evidence: Option<Option<String>>,
    /// A new blocked/deferred note, or `null` to clear it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub note: Option<Option<String>>,
    /// A replacement reference set — the whole set, since a partial edit
    /// of a sorted set has no canonical line of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub references: Option<References>,
    /// New display-only priority (D11), or `null` to clear it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub priority: Option<Option<Priority>>,
    /// A new until-date (D9), pure metadata, or `null` to clear it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub until: Option<Option<Date>>,
    /// A new parent epic — a reparenting, checked like one (§5.1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub epic: Option<EpicId>,
    /// The task's wave membership (D32): absent leaves it untouched,
    /// `null` clears it, a value sets it. The wave must exist in the
    /// task's graph (`unknown_id` otherwise).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub wave: Option<Option<WaveId>>,
}

/// The patchable fields of an [`Epic`], under [`TaskPatch`]'s wire
/// convention. An epic has no timestamps (§3), so its audit instant is the
/// event's `ts` alone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpicPatch {
    /// A new title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// A new description.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// A new status.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    /// A replacement reference set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub references: Option<References>,
}

/// The patchable fields of a [`Wave`] (D32), under [`TaskPatch`]'s wire
/// convention. A wave has no timestamps (§3), so its audit instant is the
/// event's `ts` alone; its status is descriptive and carries no closure
/// discipline.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WavePatch {
    /// A new title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// A new description.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// A new descriptive status (D32 — no closure discipline).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    /// A replacement reference set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub references: Option<References>,
}

/// The patchable fields of a [`Decision`], under [`TaskPatch`]'s wire
/// convention. Signing one changes no edge — its `blocks` edges simply stop
/// gating (§3/D10).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionPatch {
    /// A new title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// A new status; `signed`/`superseded` require a resolution (§3).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<DecisionStatus>,
    /// A replacement option list, in authoring order.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<String>>,
    /// A new recommendation, or `null` to clear it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub recommendation: Option<Option<String>>,
    /// A new resolution, or `null` to clear it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub resolution: Option<Option<String>>,
    /// A new proposer confidence.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<Confidence>,
    /// A replacement reference set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub references: Option<References>,
}

/// The patchable fields of a [`Doc`], under [`TaskPatch`]'s wire
/// convention. The `path` is absent: it moves through
/// [`Event::DocSetPath`](super::Event::DocSetPath), §6/D10's separately
/// audited verb.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocPatch {
    /// A new title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// A new version string.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// A replacement reference set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub references: Option<References>,
}

/// Deserializes one patch field whose node field is itself optional.
///
/// JSON has a single spelling for "no value", so serde's derived
/// `Option<Option<T>>` cannot tell an absent field (leave it alone) from a
/// `null` one (clear it) — both arrive as `None`. `#[serde(default)]` fills
/// the absent case, and this function the present one, wrapping whatever
/// the inner option read: `null` becomes `Some(None)`, a value
/// `Some(Some(value))`. Without it a clearing patch would replay as a
/// no-op and the replayed graph would not equal the one that was written.
pub(super) fn double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// Writes a [`TaskPatch`] onto a task: every `Some` replaces its field
/// whole, every `None` leaves it. The one place a patch DTO becomes a
/// node mutation, shared by the live append path and by replay.
pub fn apply_task_patch(task: &mut Task, patch: &TaskPatch) {
    if let Some(title) = &patch.title {
        task.title = title.clone();
    }
    if let Some(body) = &patch.body {
        task.body = body.clone();
    }
    if let Some(kind) = patch.kind {
        task.kind = kind;
    }
    if let Some(status) = patch.status {
        task.status = status;
    }
    if let Some(verify) = &patch.verify {
        task.verify = verify.clone();
    }
    if let Some(evidence) = &patch.evidence {
        task.evidence = evidence.clone();
    }
    if let Some(note) = &patch.note {
        task.note = note.clone();
    }
    if let Some(references) = &patch.references {
        task.references = references.clone();
    }
    if let Some(priority) = &patch.priority {
        task.priority = *priority;
    }
    if let Some(until) = &patch.until {
        task.until = until.clone();
    }
    if let Some(epic) = &patch.epic {
        task.epic = epic.clone();
    }
    if let Some(wave) = &patch.wave {
        task.wave = wave.clone();
    }
}

/// Writes an [`EpicPatch`] onto an epic — [`apply_task_patch`]'s
/// contract over the epic's fields.
pub fn apply_epic_patch(epic: &mut Epic, patch: &EpicPatch) {
    if let Some(title) = &patch.title {
        epic.title = title.clone();
    }
    if let Some(description) = &patch.description {
        epic.description = description.clone();
    }
    if let Some(status) = patch.status {
        epic.status = status;
    }
    if let Some(references) = &patch.references {
        epic.references = references.clone();
    }
}

/// Writes a [`WavePatch`] onto a wave — [`apply_task_patch`]'s contract
/// over the wave's fields.
pub fn apply_wave_patch(wave: &mut Wave, patch: &WavePatch) {
    if let Some(title) = &patch.title {
        wave.title = title.clone();
    }
    if let Some(description) = &patch.description {
        wave.description = description.clone();
    }
    if let Some(status) = patch.status {
        wave.status = status;
    }
    if let Some(references) = &patch.references {
        wave.references = references.clone();
    }
}

/// Writes a [`DecisionPatch`] onto a decision — [`apply_task_patch`]'s
/// contract over the decision's fields.
pub fn apply_decision_patch(decision: &mut Decision, patch: &DecisionPatch) {
    if let Some(title) = &patch.title {
        decision.title = title.clone();
    }
    if let Some(status) = patch.status {
        decision.status = status;
    }
    if let Some(options) = &patch.options {
        decision.options = options.clone();
    }
    if let Some(recommendation) = &patch.recommendation {
        decision.recommendation = recommendation.clone();
    }
    if let Some(resolution) = &patch.resolution {
        decision.resolution = resolution.clone();
    }
    if let Some(confidence) = patch.confidence {
        decision.confidence = confidence;
    }
    if let Some(references) = &patch.references {
        decision.references = references.clone();
    }
}

/// Writes a [`DocPatch`] onto a doc — [`apply_task_patch`]'s contract
/// over the doc's fields. The path is not patchable here.
pub fn apply_doc_patch(doc: &mut Doc, patch: &DocPatch) {
    if let Some(title) = &patch.title {
        doc.title = title.clone();
    }
    if let Some(version) = &patch.version {
        doc.version = version.clone();
    }
    if let Some(references) = &patch.references {
        doc.references = references.clone();
    }
}
