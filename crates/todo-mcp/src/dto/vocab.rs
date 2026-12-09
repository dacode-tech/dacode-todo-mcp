//! The shared vocabulary mirrors of §3: the server-local spellings of the
//! domain's closed enums — [`StatusDto`] (D9, aliased on input by D31),
//! [`TaskKindDto`], [`DecisionStatusDto`] (D10), [`PriorityDto`] (D11),
//! [`ConfidenceDto`] (D10), [`ReferenceKindDto`] (D10), [`SizeDto`] (D22)
//! and [`HandoverScopeDto`] (D32, D33) — re-exported by the parent module
//! so every tool cluster keeps one import path.
//!
//! The scalar vocabulary enums are `#[schemars(inline)]`: their schemas
//! reach each use site inline rather than as a `$defs` entry — the flat
//! presentation t88 pinned. The tagged [`HandoverScopeDto`] stays a
//! definition, its shape not an enum-of-consts.
//!
//! [`StatusDto`] carries the module's one hand-written parser, D31's
//! alias boundary: input accepts the `in_progress` spellings and
//! canonicalizes them to `in_work` here, at the tool boundary, so the
//! domain's `Status` and every persisted event keep one spelling; the six
//! canonical spellings stay exact.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use todo_domain::{
    Confidence, DecisionStatus, HandoverScope, Priority, ReferenceKind, Size, Status, TaskKind,
};

/// The wire mirror of the task/epic lifecycle status (§3, D9): `open`, `in_work`, `blocked`, `deferred`, `closed`, `wontfix`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum StatusDto {
    /// Not started; actionable if the graph says so (§5.2).
    Open,
    /// Being worked on; actionable.
    InWork,
    /// Externally stuck; never actionable, requires a note.
    Blocked,
    /// Deliberately postponed (D9); never actionable, requires a note.
    Deferred,
    /// Finished with evidence of completed work.
    Closed,
    /// The one terminal that unblocks successors without evidence of completed work (§5.1).
    Wontfix,
}

impl From<Status> for StatusDto {
    fn from(status: Status) -> Self {
        match status {
            Status::Open => Self::Open,
            Status::InWork => Self::InWork,
            Status::Blocked => Self::Blocked,
            Status::Deferred => Self::Deferred,
            Status::Closed => Self::Closed,
            Status::Wontfix => Self::Wontfix,
        }
    }
}

/// The input side of the vocabulary, D31's alias: the six canonical
/// spellings are accepted exactly, and `in_progress` — with hyphen,
/// space, case or no-separator variants — reads as `in_work`. Parsing
/// happens here, at the tool boundary, so the domain's `Status` and
/// every persisted event keep one spelling — an alias can never reach
/// the log. The error is serde's `unknown_variant`, so the wire's
/// "expected one of ..." text is unchanged.
impl<'de> Deserialize<'de> for StatusDto {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        match raw.as_str() {
            "open" => Ok(Self::Open),
            "in_work" => Ok(Self::InWork),
            "blocked" => Ok(Self::Blocked),
            "deferred" => Ok(Self::Deferred),
            "closed" => Ok(Self::Closed),
            "wontfix" => Ok(Self::Wontfix),
            _ => {
                let normalized = raw.trim().to_ascii_lowercase().replace(['-', ' '], "_");
                match normalized.as_str() {
                    "in_progress" | "inprogress" => Ok(Self::InWork),
                    _ => Err(serde::de::Error::unknown_variant(
                        &raw,
                        &[
                            "open", "in_work", "blocked", "deferred", "closed", "wontfix",
                        ],
                    )),
                }
            }
        }
    }
}

/// The input direction of the vocabulary: a `task_list` filter value
/// back into the domain's enum, variant-for-variant and total.
impl From<StatusDto> for Status {
    fn from(status: StatusDto) -> Self {
        match status {
            StatusDto::Open => Self::Open,
            StatusDto::InWork => Self::InWork,
            StatusDto::Blocked => Self::Blocked,
            StatusDto::Deferred => Self::Deferred,
            StatusDto::Closed => Self::Closed,
            StatusDto::Wontfix => Self::Wontfix,
        }
    }
}

/// The wire mirror of the task-kind vocabulary (§3): `task`, `gate`, `finding`, `debt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum TaskKindDto {
    /// One unit of work.
    Task,
    /// A checkpoint that must pass.
    Gate,
    /// Discovered along the way, not the point of the task.
    Finding,
    /// A deliberate shortcut, recorded rather than forgotten.
    Debt,
}

impl From<TaskKind> for TaskKindDto {
    fn from(kind: TaskKind) -> Self {
        match kind {
            TaskKind::Task => Self::Task,
            TaskKind::Gate => Self::Gate,
            TaskKind::Finding => Self::Finding,
            TaskKind::Debt => Self::Debt,
        }
    }
}

/// The input direction of the vocabulary: a `task_list` filter value
/// back into the domain's enum, variant-for-variant and total.
impl From<TaskKindDto> for TaskKind {
    fn from(kind: TaskKindDto) -> Self {
        match kind {
            TaskKindDto::Task => Self::Task,
            TaskKindDto::Gate => Self::Gate,
            TaskKindDto::Finding => Self::Finding,
            TaskKindDto::Debt => Self::Debt,
        }
    }
}

/// The wire mirror of the decision lifecycle status (D10): `open`, `signed`, `superseded`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum DecisionStatusDto {
    /// Awaiting the user's sign-off; may block tasks and epics.
    Open,
    /// Signed off; its blocks edges simply stop gating (§5.1).
    Signed,
    /// Replaced by a later decision; stops gating like `signed`.
    Superseded,
}

impl From<DecisionStatus> for DecisionStatusDto {
    fn from(status: DecisionStatus) -> Self {
        match status {
            DecisionStatus::Open => Self::Open,
            DecisionStatus::Signed => Self::Signed,
            DecisionStatus::Superseded => Self::Superseded,
        }
    }
}

/// The input direction of the vocabulary: a `decision_add`/`decision_update` status back into the domain's enum, variant-for-variant and total.
impl From<DecisionStatusDto> for DecisionStatus {
    fn from(status: DecisionStatusDto) -> Self {
        match status {
            DecisionStatusDto::Open => Self::Open,
            DecisionStatusDto::Signed => Self::Signed,
            DecisionStatusDto::Superseded => Self::Superseded,
        }
    }
}

/// The wire mirror of the agent-set triage priority (D11): `high`, `medium`, `low` — display-only, never an ordering input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum PriorityDto {
    /// Triage: look at this first.
    High,
    /// Triage: normal attention.
    Medium,
    /// Triage: look at this last.
    Low,
}

impl From<Priority> for PriorityDto {
    fn from(priority: Priority) -> Self {
        match priority {
            Priority::High => Self::High,
            Priority::Medium => Self::Medium,
            Priority::Low => Self::Low,
        }
    }
}

/// The input direction of the vocabulary: a `task_add`/`task_update` priority back into the domain's enum, variant-for-variant and total.
impl From<PriorityDto> for Priority {
    fn from(priority: PriorityDto) -> Self {
        match priority {
            PriorityDto::High => Self::High,
            PriorityDto::Medium => Self::Medium,
            PriorityDto::Low => Self::Low,
        }
    }
}

/// The wire mirror of the proposer confidence scale (D10): `low`, `medium`, `high`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum ConfidenceDto {
    /// The shape is a guess; expect rework.
    Low,
    /// Reasoned, with known open edges.
    Medium,
    /// As settled as a proposal can be.
    High,
}

impl From<Confidence> for ConfidenceDto {
    fn from(confidence: Confidence) -> Self {
        match confidence {
            Confidence::Low => Self::Low,
            Confidence::Medium => Self::Medium,
            Confidence::High => Self::High,
        }
    }
}

/// The input direction of the vocabulary: a `decision_add`/`decision_update` confidence back into the domain's enum, variant-for-variant and total.
impl From<ConfidenceDto> for Confidence {
    fn from(confidence: ConfidenceDto) -> Self {
        match confidence {
            ConfidenceDto::Low => Self::Low,
            ConfidenceDto::Medium => Self::Medium,
            ConfidenceDto::High => Self::High,
        }
    }
}

/// The wire mirror of the reference-kind vocabulary (§3, D10): `tracker`, `url`, `doc`, `spec`, `file`, `other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum ReferenceKindDto {
    /// An external issue tracker entry (e.g. a JIRA key).
    Tracker,
    /// A URL.
    Url,
    /// A registered document, optionally with a `#anchor` section suffix.
    Doc,
    /// A spec section citation.
    Spec,
    /// A file path.
    File,
    /// Anything else.
    Other,
}

impl From<ReferenceKind> for ReferenceKindDto {
    fn from(kind: ReferenceKind) -> Self {
        match kind {
            ReferenceKind::Tracker => Self::Tracker,
            ReferenceKind::Url => Self::Url,
            ReferenceKind::Doc => Self::Doc,
            ReferenceKind::Spec => Self::Spec,
            ReferenceKind::File => Self::File,
            ReferenceKind::Other => Self::Other,
        }
    }
}

/// The input direction of the vocabulary: a reference entry's kind back into the domain's enum, variant-for-variant and total.
impl From<ReferenceKindDto> for ReferenceKind {
    fn from(kind: ReferenceKindDto) -> Self {
        match kind {
            ReferenceKindDto::Tracker => Self::Tracker,
            ReferenceKindDto::Url => Self::Url,
            ReferenceKindDto::Doc => Self::Doc,
            ReferenceKindDto::Spec => Self::Spec,
            ReferenceKindDto::File => Self::File,
            ReferenceKindDto::Other => Self::Other,
        }
    }
}

/// The wire mirror of the size vocabulary (§15, D22): `s`, `m`, `l`, `xl` — the volume axis the reward scales on, one vocabulary shared by the two buckets a task carries (the `estimate` planned at creation, the actual reported at closure).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum SizeDto {
    /// The smallest bucket.
    S,
    /// The default-sized bucket in a typical config.
    M,
    /// The large bucket.
    L,
    /// The largest bucket.
    Xl,
}

impl From<Size> for SizeDto {
    fn from(size: Size) -> Self {
        match size {
            Size::S => Self::S,
            Size::M => Self::M,
            Size::L => Self::L,
            Size::Xl => Self::Xl,
        }
    }
}

/// The input direction of the vocabulary: an `estimate` or actual-size
/// parameter back into the domain's enum, variant-for-variant and
/// total.
impl From<SizeDto> for Size {
    fn from(size: SizeDto) -> Self {
        match size {
            SizeDto::S => Self::S,
            SizeDto::M => Self::M,
            SizeDto::L => Self::L,
            SizeDto::Xl => Self::Xl,
        }
    }
}

/// The wire mirror of a handover's scope (§3, D33): `{"kind":"epic","id":…}` or `{"kind":"wave","id":…}` — a validated reference to an epic or a wave, not a parent edge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum HandoverScopeDto {
    /// An epic-scoped recording.
    Epic {
        /// The scoped epic id, e.g. `camera:E1`.
        id: String,
    },
    /// A wave-scoped recording — the cross-epic case (D33).
    Wave {
        /// The scoped wave id, e.g. `camera:W2`.
        id: String,
    },
}

impl From<&HandoverScope> for HandoverScopeDto {
    fn from(scope: &HandoverScope) -> Self {
        match scope {
            HandoverScope::Epic { id } => Self::Epic { id: id.to_string() },
            HandoverScope::Wave { id } => Self::Wave { id: id.to_string() },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::StatusDto;

    #[test]
    fn input_aliases_canonicalize_to_in_work() {
        for raw in [
            "in_progress",
            "in-progress",
            "in progress",
            "IN_PROGRESS",
            "inprogress",
            "INPROGRESS",
            " in_progress ",
        ] {
            let parsed: StatusDto = serde_json::from_value(serde_json::json!(raw)).unwrap();
            assert_eq!(parsed, StatusDto::InWork, "{raw:?}");
        }
        for (raw, expected) in [
            ("open", StatusDto::Open),
            ("in_work", StatusDto::InWork),
            ("blocked", StatusDto::Blocked),
            ("deferred", StatusDto::Deferred),
            ("closed", StatusDto::Closed),
            ("wontfix", StatusDto::Wontfix),
        ] {
            let parsed: StatusDto = serde_json::from_value(serde_json::json!(raw)).unwrap();
            assert_eq!(parsed, expected, "{raw:?}");
        }
        // The narrow boundary: only the alias folds case/separators; the
        // canonical spellings are exact, and `pending` is not forgiven.
        for raw in ["pending", "OPEN", "In_Work", " open ", "in_work "] {
            let error = serde_json::from_value::<StatusDto>(serde_json::json!(raw)).unwrap_err();
            assert!(
                error.to_string().contains("unknown variant"),
                "{raw:?}: {error}"
            );
        }
    }
}
