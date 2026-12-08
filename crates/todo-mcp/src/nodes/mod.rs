//! The mutation cluster (§6, t36): the node-CRUD tools that write the
//! graph — `epic_add`/`epic_update`, `task_add`/`task_update`,
//! `decision_add`/`decision_update`, `doc_register`/`doc_set_path`/
//! `doc_update` — thin translations of the `Store` trait's mutations
//! onto the wire. Every mutation already exists below this crate (§2:
//! the wire converts, it does not decide), so no file here holds
//! domain logic: each tool parses its parameters, resolves the repo,
//! converts the wire shapes into the store's drafts and patches, and
//! answers with the new state (§6's frame — a client never needs a
//! read-after-write round trip).
//!
//! Five files since U78's file-size split, the render tree's family
//! shape: this one is the cluster's home — the shared conversion
//! helpers, the epic and task families (the task pair carrying §15's
//! closure routing); `decisions` the decision pair, `docs` the doc
//! trio, `waves` the wave trio, `handovers` the handover trio, each
//! with its own router merged into the server's one map (state.rs's
//! `merged_router` — the split is wire-invisible).
//!
//! This module is over the 600-line target by recorded exception
//! (board §5/U111): the split is the task pair into `nodes/tasks.rs`,
//! the decisions/docs family shape.
//!
//! # The clock
//!
//! The server is the store's caller, so it stamps: **one
//! [`time::now`] read per tool call**, taken after the parse and the
//! resolve and used as the mutation's `at` — an add stamps `created`
//! and `updated` with the same instant; an update or `doc_set_path`
//! stamps `updated` alone. `time.rs` is the clock's one home and no
//! injection seam is added: a fake-clock seam would be a production
//! surface for a test concern. The consequence splits the cluster by
//! a real property — clock-freeness of the response: epics carry no
//! timestamps (§3), so `epic_add`/`epic_update` answers are fully
//! deterministic and golden-pinnable, while the eight stamped writers
//! — the task pair here, the other six in their family files —
//! embed the instant and assert in-test around the extracted stamp
//! (stated where the next writer task reads it: the write suite's
//! module doc).
//!
//! # The shapes
//!
//! The add params mirror the domain drafts field-for-field (§6):
//! enums as the `dto.rs` mirrors, ids and slugs as plain `String`s
//! parsed with `FromStr` — a malformed value is §6.1's `invalid`
//! through the carrier before the store is touched (the
//! registry.rs/query.rs/listing.rs precedent) — `until` a `String`
//! parsed to a `Date` in the body, and `references` an optional list
//! of [`ReferenceParam`] converted per entry through the domain's
//! validating constructor (a bad target is `invalid`, never a
//! codeless deserialization fault: §6.1 names "a bad … reference
//! inside a string parameter" as `invalid`'s). `status` is required
//! on every add — the draft requires it, and a defaulted status would
//! hide which closure discipline the caller is reaching for.
//!
//! The update params mirror the store's patch DTOs (`event.rs`:
//! `TaskPatch` and its sibling DTOs) field-for-field with wire
//! types, so the semantics a client sees are the semantics the log
//! records: RFC 7386 three-state — a field absent is untouched,
//! `null` clears an optional one, a value replaces it whole. The
//! three-state fields deserialize through a server-local
//! [`double_option`] (the store's own `event.rs` precedent is private
//! there, so this is a copy, not a lift; the semantics are pinned by
//! the tests, not by shared code). `task_update`'s `epic` is a plain
//! `Option` — a reparenting cannot be "cleared" — and maps straight
//! onto `TaskPatch::epic` (§5.1: reparenting is a validated update,
//! no separate verb, in the log or on the wire).
//!
//! # The closure discipline
//!
//! `verify`, `evidence`, `note` and `resolution` are optional
//! parameters whose absence is a domain error with its §6.1 code —
//! never schema-required fields. `task_add` without `verify` answers
//! `missing_verify`; reaching `closed` without `evidence` answers
//! `missing_evidence`; reaching `blocked`/`deferred` without `note`
//! answers `missing_note`; the decision pair's `signed`/`superseded`
//! without `resolution` answers `missing_resolution` (restated in
//! `decisions`'s doc). All four arrive as
//! `StoreError::Domain` → [`crate::ToolError`] → the committed D15's
//! carrier, inherited from lib.rs — this cluster restates none of it.
//! A schema-required `verify` would demote §6.1's own example into
//! rmcp's codeless argument fault, which is exactly what §6's frame
//! ("the board's culture becomes the API's contract") forbids.
//!
//! # The rewards closure path (§15, D24)
//!
//! `task_update` is the closure call: on a patch that sets
//! `status: closed` over a root whose config is present and enabled,
//! the answer routes through the store's `close_task` (the grant
//! path, the actual size riding its parameter — never a task patch
//! field) and the response gains the reward line and, on a trigger,
//! the reflection question. Every other patch — no closing status, no
//! config, `enabled: false` — is the raw `update_task` path, and the
//! response is the plain task state, byte-identical to the pre-E13
//! wire: §15's fence, the opt-in's whole safety. The line, the
//! questions and the trigger detection live in `crate::rewards`
//! (this cluster renders; that module computes nothing the store did
//! not report). `task_add`'s `estimate` is wire-write-only by the
//! same signed shape: §15's wire paragraph names the input alone, and
//! the task DTOs' bytes are the goldens' to keep.
//!
//! # The vocabulary boundary
//!
//! `status`/`kind`/`confidence`/`priority`/reference `kind` are typed
//! enums in the params: a wrong spelling is rmcp's own codeless
//! argument fault, not `invalid` — §6.1's consequence text scopes
//! `invalid` to values this server *parses* (slug, id, date,
//! reference), and the input schema itself enumerates the closed
//! sets. The t35 pin covers the mechanism; the `epic_add` golden
//! carries one instance on an add path.
//!
//! # The failure arm
//!
//! Every tool's failure arm is `Err(e) => Ok(error_carrier(&e.code,
//! &e.message))` over [`crate::ToolError`] — the one error-mapping
//! layer (lib.rs). The nine tools carry no `read_only_hint` (they are
//! writes — the annotation is absent, not `false`-asserted) and
//! `open_world_hint = false` (they touch only the local store), and
//! each declares its `output_schema` (the committed D15: the node
//! DTOs, all existing in `dto.rs`). The state lock is taken and
//! dropped inside the sync body (§8, the lib module doc's rule — no
//! `.await` after acquisition).

mod decisions;
mod docs;
mod handovers;
mod waves;

use std::str::FromStr;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ErrorData};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer};
use todo_domain::{
    Date, EpicDraft, EpicId, Priority, Reference, ReferenceKind, References, Size, Status,
    TaskDraft, TaskId, TaskKind, ValueError, WaveId,
};

use todo_store::{EpicPatch, TaskPatch};

use crate::dto::{
    EpicDto, PriorityDto, ReferenceParam, SizeDto, StatusDto, TaskDto, TaskKindDto, TaskUpdateDto,
};
use crate::rewards::{
    epic_complete, milestone_of, milestone_question, reward_line, threshold_question,
};
use crate::{ServerState, TodoServer, ToolError, error_carrier, repo_of, structured, time};

// =================================================================
// The shared helpers
// =================================================================

/// Deserializes one three-state patch field whose node field is
/// itself optional — the wire half of RFC 7386's reading this
/// cluster's update params share with the store's patches: an absent
/// field is untouched, a `null` one clears, a value replaces. JSON
/// has a single spelling for "no value", so serde's derived
/// `Option<Option<T>>` cannot tell absent from `null` — both arrive
/// as `None` — and `#[serde(default)]` plus this function split them:
/// `null` becomes `Some(None)`, a value `Some(Some(value))`. The
/// store's `event.rs` runs the identical copy privately (a
/// cross-crate lift would widen the engine's public surface for one
/// ten-line function), so the semantics are pinned here by the write
/// suite, not by shared code.
fn double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

// =================================================================
// The conversion helpers
// =================================================================

/// Parses one id, slug or date parameter: a malformed value is
/// §6.1's `invalid` (U9's mapping of the domain's `ValueError`)
/// before the store is touched. The query/listing clusters' own
/// copies are private to their files (sha-pinned gate lines there),
/// so this is this cluster's — a per-cluster copy, not a
/// shared-surface change.
fn parse_value<T>(value: &str) -> Result<T, ToolError>
where
    T: FromStr<Err = ValueError>,
{
    T::from_str(value).map_err(ToolError::from)
}

/// Converts one wire reference list into the domain's canonically
/// sorted set: each entry goes through the domain's validating
/// constructor, so a bad target (an anchor on a non-`doc` kind, an
/// empty target) is §6.1's `invalid` through the carrier — never a
/// codeless deserialization fault, because the target and note are
/// string parameters this server parses (§6.1's consequence text);
/// only the *kind* is vocabulary, and a wrong spelling there is
/// rmcp's argument fault before this function runs. `None` means the
/// empty set on an add and "untouched" on an update — the caller
/// decides which.
fn references_of(list: &[ReferenceParam]) -> Result<References, ToolError> {
    let mut references = References::new();
    for entry in list {
        let reference = Reference::new(
            ReferenceKind::from(entry.kind),
            entry.target.clone(),
            entry.note.clone(),
        )
        .map_err(ToolError::from)?;
        references.insert(reference).map_err(ToolError::from)?;
    }
    Ok(references)
}

/// Parses a three-state `until` parameter's inner value: the wire
/// carries `Option<Option<String>>`, the patch wants
/// `Option<Option<Date>>`, and a malformed date is `invalid` before
/// the store is touched.
fn until_of(value: &Option<Option<String>>) -> Result<Option<Option<Date>>, ToolError> {
    value
        .as_ref()
        .map(|inner| inner.as_deref().map(Date::parse).transpose())
        .transpose()
        .map_err(ToolError::from)
}

/// The three-state `wave` parameter: absent untouched, `null` clears, a
/// value is parsed (a malformed id is `invalid`). Existence is the
/// store's own `unknown_id` — the domain is the validation authority, so
/// the wire does not re-read the graph and cannot change error
/// precedence.
fn wave_of(value: &Option<Option<String>>) -> Result<Option<Option<WaveId>>, ToolError> {
    match value {
        None => Ok(None),
        Some(None) => Ok(Some(None)),
        Some(Some(raw)) => Ok(Some(Some(parse_value::<WaveId>(raw)?))),
    }
}

// =================================================================
// The add params — the domain drafts, wire-typed
// =================================================================

/// `epic_add`'s parameters (§6): the epic's every field except the identity the graph allocates — an epic carries no timestamps (§3).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct EpicAddParams {
    /// The repository's stable slug key (§7): ASCII lowercase segments joined by single hyphens; the repo whose graph gains the epic; absent means the configured default repo; an explicit value always wins.
    pub repo: Option<String>,
    /// Short human title.
    pub title: String,
    /// Longer prose description.
    pub description: String,
    /// Lifecycle status: open, in_work, blocked, deferred, closed or wontfix.
    pub status: StatusDto,
    /// External references (D10); absent means the empty set.
    pub references: Option<Vec<ReferenceParam>>,
}

/// `task_add`'s parameters (§6): the task's every field except the identity and the timestamps — `created`/`updated` are the server's one clock read.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct TaskAddParams {
    /// The repository's stable slug key (§7): ASCII lowercase segments joined by single hyphens; the repo whose graph gains the task; absent means the configured default repo; an explicit value always wins.
    pub repo: Option<String>,
    /// The parent epic's id, e.g. `camera:E1` — the tree edge (§5.1); an epic the graph does not hold is `unknown_id`.
    pub epic: String,
    /// The optional wave this task belongs to (D32), e.g. `camera:W2` — one wave at most; a wave the graph does not hold is `unknown_id`.
    pub wave: Option<String>,
    /// What kind of work this records: task, gate, finding or debt.
    pub kind: TaskKindDto,
    /// Short human title.
    pub title: String,
    /// Longer prose body.
    pub body: String,
    /// Lifecycle status: open, in_work, blocked, deferred, closed or wontfix — the closure discipline is checked over the result.
    pub status: StatusDto,
    /// The method that will prove it done — required at creation (`missing_verify` otherwise).
    pub verify: Option<String>,
    /// What was actually run and seen — required to reach `closed` (`missing_evidence` otherwise).
    pub evidence: Option<String>,
    /// Why it is stuck or postponed — required to reach `blocked` and `deferred` (`missing_note` otherwise).
    pub note: Option<String>,
    /// External references (D10); absent means the empty set.
    pub references: Option<Vec<ReferenceParam>>,
    /// Agent-set triage priority (D11) — display-only, never an ordering input.
    pub priority: Option<PriorityDto>,
    /// Optional until-date (D9), pure metadata — `YYYY-MM-DD`.
    pub until: Option<String>,
    /// The planned size bucket (§15, D22): s, m, l or xl — the pre-flight guess, recorded before the work; absent (or `null`, the same bytes to a creation call — nothing to clear yet) means no estimate, and the task closes against the config's default bucket.
    pub estimate: Option<SizeDto>,
}

// =================================================================
// The update params — the store's patches, wire-typed
// =================================================================

/// `epic_update`'s parameters (§6): the patchable epic fields — an absent field is untouched, a value replaces it whole; an epic's strings cannot be cleared, only replaced.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct EpicUpdateParams {
    /// The repository's stable slug key (§7): ASCII lowercase segments joined by single hyphens; the repo whose graph holds the epic; absent means the configured default repo; an explicit value always wins.
    pub repo: Option<String>,
    /// The epic's id, e.g. `camera:E1`.
    pub epic: String,
    /// A new title; absent leaves the field untouched.
    pub title: Option<String>,
    /// A new description; absent leaves the field untouched.
    pub description: Option<String>,
    /// A new lifecycle status; absent leaves the field untouched.
    pub status: Option<StatusDto>,
    /// A replacement reference set — the whole set, canonically sorted; absent leaves the field untouched.
    pub references: Option<Vec<ReferenceParam>>,
}

/// `task_update`'s parameters (§6): the patchable task fields under RFC 7386's three-state reading — absent is untouched, `null` clears an optional field, a value replaces it whole.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct TaskUpdateParams {
    /// The repository's stable slug key (§7): ASCII lowercase segments joined by single hyphens; the repo whose graph holds the task; absent means the configured default repo; an explicit value always wins.
    pub repo: Option<String>,
    /// The task's id, e.g. `camera:U7`.
    pub task: String,
    /// A new title; absent leaves the field untouched.
    pub title: Option<String>,
    /// A new body; absent leaves the field untouched.
    pub body: Option<String>,
    /// A new task kind; absent leaves the field untouched.
    pub kind: Option<TaskKindDto>,
    /// A new lifecycle status; the closure discipline is checked over the result.
    pub status: Option<StatusDto>,
    /// A new verify method; absent leaves the field untouched, `null` clears it, a value replaces it.
    #[serde(default, deserialize_with = "double_option")]
    pub verify: Option<Option<String>>,
    /// New closure evidence; absent leaves the field untouched, `null` clears it, a value replaces it.
    #[serde(default, deserialize_with = "double_option")]
    pub evidence: Option<Option<String>>,
    /// A new blocked/deferred note; absent leaves the field untouched, `null` clears it, a value replaces it.
    #[serde(default, deserialize_with = "double_option")]
    pub note: Option<Option<String>>,
    /// A replacement reference set — the whole set, canonically sorted; absent leaves the field untouched.
    pub references: Option<Vec<ReferenceParam>>,
    /// New display-only priority (D11); absent leaves the field untouched, `null` clears it, a value replaces it.
    #[serde(default, deserialize_with = "double_option")]
    pub priority: Option<Option<PriorityDto>>,
    /// A new until-date (D9); absent leaves the field untouched, `null` clears it, a value replaces it — `YYYY-MM-DD`.
    #[serde(default, deserialize_with = "double_option")]
    pub until: Option<Option<String>>,
    /// A new parent epic — a reparenting, checked like one (§5.1); absent leaves the task where it is.
    pub epic: Option<String>,
    /// The task's wave membership (D32); absent leaves it untouched, `null` clears it, a value sets it — the wave must exist in this repo.
    #[serde(default, deserialize_with = "double_option")]
    pub wave: Option<Option<String>>,
    /// The actual size reported at the closure call (§15): s, m, l or xl — meaningful only when the patch closes the task (status `closed`) on a rewards-enabled root, where it rides the store's grant path; absent falls to the config's default bucket, and every other patch ignores it.
    pub actual_size: Option<SizeDto>,
}

// =================================================================
// The answer helpers — parse, resolve, convert, mutate
// =================================================================

/// `epic_add`'s answer: parse, resolve, convert, stamp, add.
fn answer_epic_add(
    state: &mut ServerState<'_>,
    params: &EpicAddParams,
) -> Result<EpicDto, ToolError> {
    let slug = repo_of(state, params.repo.as_deref())?;
    let references = references_of(params.references.as_deref().unwrap_or(&[]))?;
    let draft = EpicDraft {
        title: params.title.clone(),
        description: params.description.clone(),
        status: Status::from(params.status),
        references,
    };
    let epic = state.write(&slug, |store| store.add_epic(draft, time::now()))?;
    Ok(EpicDto::from(&epic))
}

/// `epic_update`'s answer: parse, resolve, convert, stamp, patch.
fn answer_epic_update(
    state: &mut ServerState<'_>,
    params: &EpicUpdateParams,
) -> Result<EpicDto, ToolError> {
    let slug = repo_of(state, params.repo.as_deref())?;
    let epic = parse_value::<EpicId>(&params.epic)?;
    let references = params
        .references
        .as_deref()
        .map(references_of)
        .transpose()?;
    let patch = EpicPatch {
        title: params.title.clone(),
        description: params.description.clone(),
        status: params.status.map(Status::from),
        references,
    };
    let epic = state.write(&slug, |store| store.update_epic(epic, time::now(), patch))?;
    Ok(EpicDto::from(&epic))
}

/// `task_add`'s answer: parse, resolve, convert, stamp, add.
fn answer_task_add(
    state: &mut ServerState<'_>,
    params: &TaskAddParams,
) -> Result<TaskDto, ToolError> {
    let slug = repo_of(state, params.repo.as_deref())?;
    let epic = parse_value::<EpicId>(&params.epic)?;
    let wave = params
        .wave
        .as_deref()
        .map(parse_value::<WaveId>)
        .transpose()?;
    let references = references_of(params.references.as_deref().unwrap_or(&[]))?;
    let until = params
        .until
        .as_deref()
        .map(Date::parse)
        .transpose()
        .map_err(ToolError::from)?;
    let draft = TaskDraft {
        wave,
        epic,
        kind: TaskKind::from(params.kind),
        title: params.title.clone(),
        body: params.body.clone(),
        status: Status::from(params.status),
        verify: params.verify.clone(),
        evidence: params.evidence.clone(),
        note: params.note.clone(),
        references,
        priority: params.priority.map(Priority::from),
        until,
        estimate: params.estimate.map(Size::from),
    };
    let task = state.write(&slug, |store| store.add_task(draft, time::now()))?;
    Ok(TaskDto::from(&task))
}

/// `task_update`'s answer: parse, resolve, convert, stamp, patch —
/// and, on a closing patch over a rewards-enabled root, the
/// closure-aware path (§15, D24): the store's `close_task` grants on
/// the transition, and the response gains the reward line and, on a
/// trigger, the reflection question. Every other call — no closing
/// status, no config, `enabled: false` — routes through the raw
/// `update_task` and answers the plain task state, byte-identical to
/// the pre-E13 wire (§15's fence).
fn answer_task_update(
    state: &mut ServerState<'_>,
    params: &TaskUpdateParams,
) -> Result<TaskUpdateDto, ToolError> {
    let slug = repo_of(state, params.repo.as_deref())?;
    let task = parse_value::<TaskId>(&params.task)?;
    let references = params
        .references
        .as_deref()
        .map(references_of)
        .transpose()?;
    let until = until_of(&params.until)?;
    let epic = params
        .epic
        .as_deref()
        .map(parse_value::<EpicId>)
        .transpose()?;
    let wave = wave_of(&params.wave)?;
    let patch = TaskPatch {
        wave,
        title: params.title.clone(),
        body: params.body.clone(),
        kind: params.kind.map(TaskKind::from),
        status: params.status.map(Status::from),
        verify: params.verify.clone(),
        evidence: params.evidence.clone(),
        note: params.note.clone(),
        references,
        priority: params.priority.map(|inner| inner.map(Priority::from)),
        until,
        epic,
    };
    let actual_size = params.actual_size.map(Size::from);
    let root = state.core.root.clone();
    // The arming resolve is the write path's first step: the reads below
    // then answer from the held graph, and each config/totals read stays
    // outside the write wrapper so a fault there evicts nothing it did
    // not touch.
    state.resolve(&slug)?;
    // §15's fence: the rewards surface engages only on a closing
    // patch — the one patch that can move a task into `closed` — so
    // every other update's bytes cannot move at all, on any root. A
    // malformed config fails the closure here, before the store is
    // touched, with the config's own named error.
    let config = if patch.status == Some(Status::Closed) {
        root.load_config()?
    } else {
        None
    };
    let Some(config) = config.filter(|config| config.enabled) else {
        let task = state.write(&slug, |store| store.update_task(task, time::now(), patch))?;
        return Ok(TaskUpdateDto::from_task(&task, None, None));
    };
    let at = time::now();
    // The grant and both triggers fire on the transition into closed
    // alone — the store's own before-check, mirrored here for the
    // trigger detection: a patch re-closing an already-closed task
    // grants nothing and asks nothing a second time.
    let before = state
        .resolve_read(&slug)?
        .graph()
        .task(&task)
        .map(|task| task.status);
    let will_close = matches!(before, Some(status) if status != Status::Closed);
    // The threshold trigger's pre-grant total: read before the
    // closure appends the grant, only when a crossing is possible.
    let pre_total = if will_close && config.reflect_every > 0 {
        Some(root.rewards_totals()?.total)
    } else {
        None
    };
    let closure = state.write(&slug, |store| {
        store.close_task(task, at, patch, actual_size)
    })?;
    let mut reflection = None;
    if will_close && closure.task.status == Status::Closed {
        // The milestone trigger: the closure completed a milestone
        // epic — the render's provenance heuristic, moved to the
        // rewards module (U62).
        let epic_id = closure.task.epic.clone();
        let source = state.resolve_read(&slug)?;
        let graph = source.graph();
        if graph.epic(&epic_id).and_then(milestone_of).is_some() && epic_complete(graph, &epic_id) {
            reflection = Some(milestone_question(&epic_id));
        }
    }
    let reward = match &closure.reward {
        Some(granted) => {
            let totals = root.rewards_totals()?;
            // The threshold trigger: strictly below before this grant,
            // at or above after — the from-below crossing, so a later
            // closure above the threshold does not re-ask. The
            // milestone question wins when both fire (the rewards
            // module's doc): one closure, one question.
            if reflection.is_none()
                && pre_total.is_some_and(|pre| pre < config.reflect_every)
                && totals.total >= config.reflect_every
            {
                reflection = Some(threshold_question(
                    config.reflect_every,
                    totals.total,
                    &config.currency,
                ));
            }
            Some(reward_line(
                granted,
                closure.task.priority,
                &config.currency,
                totals.total,
            ))
        }
        None => None,
    };
    Ok(TaskUpdateDto::from_task(&closure.task, reward, reflection))
}

// =================================================================
// The tools
// =================================================================

#[tool_router(router = nodes_router, vis = "pub(crate)")]
impl TodoServer {
    /// Add an epic: the graph allocates its id, and the response is the new state — an epic carries no timestamps, so the answer is fully deterministic.
    #[tool(
        name = "epic_add",
        output_schema = crate::schema::output_for_type::<EpicDto>(),
        annotations(open_world_hint = false)
    )]
    async fn epic_add(
        &self,
        Parameters(params): Parameters<EpicAddParams>,
    ) -> Result<CallToolResult, ErrorData> {
        // §8's serialization point: the guard is dropped at the end of
        // this sync body — no `.await` follows it.
        let mut state = self.lock_state();
        match answer_epic_add(&mut state, &params) {
            Ok(output) => structured("epic_add", output),
            Err(error) => Ok(error_carrier(&error.code, &error.message)),
        }
    }

    /// Patch an epic in place — absent fields untouched, given fields replaced whole — and answer with the new state.
    #[tool(
        name = "epic_update",
        output_schema = crate::schema::output_for_type::<EpicDto>(),
        annotations(open_world_hint = false)
    )]
    async fn epic_update(
        &self,
        Parameters(params): Parameters<EpicUpdateParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut state = self.lock_state();
        match answer_epic_update(&mut state, &params) {
            Ok(output) => structured("epic_update", output),
            Err(error) => Ok(error_carrier(&error.code, &error.message)),
        }
    }

    /// Add a task under an epic: the graph allocates its id, the closure discipline is checked over the draft, and the response is the new state with its clock-stamped `created`/`updated`.
    #[tool(
        name = "task_add",
        output_schema = crate::schema::output_for_type::<TaskDto>(),
        annotations(open_world_hint = false)
    )]
    async fn task_add(
        &self,
        Parameters(params): Parameters<TaskAddParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut state = self.lock_state();
        match answer_task_add(&mut state, &params) {
            Ok(output) => structured("task_add", output),
            Err(error) => Ok(error_carrier(&error.code, &error.message)),
        }
    }

    /// Patch a task in place — absent fields untouched, `null` clears an optional one, a value replaces it whole; `epic` reparents, validated like one — and answer with the new state, `updated` clock-stamped. On a closing patch over a rewards-enabled root the answer also carries the reward line and, on a trigger, the reflection question (§15, D24).
    #[tool(
        name = "task_update",
        output_schema = crate::schema::output_for_type::<TaskUpdateDto>(),
        annotations(open_world_hint = false)
    )]
    async fn task_update(
        &self,
        Parameters(params): Parameters<TaskUpdateParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut state = self.lock_state();
        match answer_task_update(&mut state, &params) {
            Ok(output) => structured("task_update", output),
            Err(error) => Ok(error_carrier(&error.code, &error.message)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    use tempfile::TempDir;
    use todo_domain::{
        BlocksEdge, Decision, DecisionDraft, DecisionId, Doc, DocDraft, DocId, Epic, Graph,
        Handover, HandoverDraft, Repo, RepoSlug, Task, Timestamp, Wave, WaveDraft,
    };
    use todo_store::{
        Compaction, DataRoot, DecisionPatch, DocPatch, ReflectionTrigger, RewardsTotals, Store,
        StoreError, TaskClosure, WavePatch,
    };

    use crate::CoreState;

    const AT: &str = "2026-12-01T00:00:00Z";

    fn at() -> Timestamp {
        Timestamp::parse(AT).unwrap()
    }

    fn repo() -> Repo {
        Repo {
            slug: "fixture".parse().unwrap(),
            name: "Fixture".to_owned(),
            path: "/fixture".to_owned(),
            registered_at: at(),
        }
    }

    fn epic_draft() -> EpicDraft {
        EpicDraft {
            title: "the real epic".to_owned(),
            description: String::new(),
            status: Status::Open,
            references: References::new(),
        }
    }

    fn phantom_draft(epic: &EpicId) -> TaskDraft {
        TaskDraft {
            wave: None,
            epic: epic.clone(),
            kind: TaskKind::Task,
            title: "the phantom task".to_owned(),
            body: String::new(),
            status: Status::Open,
            verify: Some("never".to_owned()),
            evidence: None,
            note: None,
            references: References::new(),
            priority: None,
            until: None,
            estimate: None,
        }
    }

    /// A store double whose graph already holds a task that never reached
    /// disk: `add_task` applies nothing and answers the failed append, the
    /// state a poisoned handle is in after an io fault.
    struct PoisonedStore {
        graph: Graph,
    }

    impl Store for PoisonedStore {
        fn create(_root: &DataRoot, _repo: Repo) -> Result<Self, StoreError> {
            unreachable!("the double is constructed directly")
        }

        fn open(_root: &DataRoot, _slug: &RepoSlug) -> Result<Self, StoreError> {
            unreachable!("the double is constructed directly")
        }

        fn graph(&self) -> &Graph {
            &self.graph
        }

        fn format_version(&self) -> u32 {
            unreachable!("the double is never asked its version")
        }

        fn snapshot(&mut self) -> Result<u64, StoreError> {
            unreachable!("the double is never snapshotted")
        }

        fn compact(&mut self) -> Result<Compaction, StoreError> {
            unreachable!("the double is never compacted")
        }

        fn add_epic(&mut self, _draft: EpicDraft, _at: Timestamp) -> Result<Epic, StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn add_task(&mut self, _draft: TaskDraft, _at: Timestamp) -> Result<Task, StoreError> {
            // The graph already holds the applied mutation (the phantom
            // task); the append is what fails, the poisoned state the
            // caller must evict.
            Err(StoreError::Io {
                detail: "append to the event log: Other".to_owned(),
            })
        }

        fn add_wave(&mut self, _draft: WaveDraft, _at: Timestamp) -> Result<Wave, StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn add_handover(
            &mut self,
            _draft: HandoverDraft,
            _at: Timestamp,
        ) -> Result<Handover, StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn update_wave(
            &mut self,
            _id: todo_domain::WaveId,
            _at: Timestamp,
            _patch: WavePatch,
        ) -> Result<Wave, StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn add_decision(
            &mut self,
            _draft: DecisionDraft,
            _at: Timestamp,
        ) -> Result<Decision, StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn add_doc(&mut self, _draft: DocDraft, _at: Timestamp) -> Result<Doc, StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn update_epic(
            &mut self,
            _id: EpicId,
            _at: Timestamp,
            _patch: EpicPatch,
        ) -> Result<Epic, StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn update_task(
            &mut self,
            _id: TaskId,
            _at: Timestamp,
            _patch: TaskPatch,
        ) -> Result<Task, StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn close_task(
            &mut self,
            _id: TaskId,
            _at: Timestamp,
            _patch: TaskPatch,
            _actual_size: Option<Size>,
        ) -> Result<TaskClosure, StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn log_reflection(
            &mut self,
            _answer: String,
            _trigger: ReflectionTrigger,
            _totals: RewardsTotals,
            _at: Timestamp,
        ) -> Result<(), StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn update_decision(
            &mut self,
            _id: DecisionId,
            _at: Timestamp,
            _patch: DecisionPatch,
        ) -> Result<Decision, StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn update_doc(
            &mut self,
            _id: DocId,
            _at: Timestamp,
            _patch: DocPatch,
        ) -> Result<Doc, StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn set_doc_path(
            &mut self,
            _id: DocId,
            _path: String,
            _at: Timestamp,
        ) -> Result<Doc, StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn set_repo_path(&mut self, _path: String, _at: Timestamp) -> Result<Repo, StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn set_repo_name(&mut self, _name: String, _at: Timestamp) -> Result<Repo, StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn delete_epic(&mut self, _id: EpicId, _at: Timestamp) -> Result<Vec<TaskId>, StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn link_blocks(&mut self, _edge: BlocksEdge, _at: Timestamp) -> Result<(), StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn unlink_blocks(&mut self, _edge: BlocksEdge, _at: Timestamp) -> Result<(), StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn link_relates(
            &mut self,
            _a: TaskId,
            _b: TaskId,
            _at: Timestamp,
        ) -> Result<(), StoreError> {
            unreachable!("the double only fakes one task append")
        }

        fn unlink_relates(
            &mut self,
            _a: TaskId,
            _b: TaskId,
            _at: Timestamp,
        ) -> Result<(), StoreError> {
            unreachable!("the double only fakes one task append")
        }
    }

    /// The one justified unit-level test: a session-fatal append fault
    /// cannot be induced over the real wire. The fake's graph holds a
    /// phantom task the disk does not, `answer_task_add` fails with `io`,
    /// the handle is evicted, and the follow-up read reopens the real
    /// store and answers without the phantom.
    #[test]
    fn a_session_fatal_write_evicts_the_handle_and_the_next_read_reopens() {
        let dir = TempDir::new().unwrap();
        let root = DataRoot::new(dir.path());
        let repo = repo();
        let slug = repo.slug.clone();
        let mut real = root.register(repo.clone()).unwrap();
        let epic = real.add_epic(epic_draft(), at()).unwrap();
        drop(real);

        let mut fake_graph = Graph::new(repo);
        let fake_epic = fake_graph.add_epic(epic_draft()).unwrap();
        assert_eq!(fake_epic.id, epic.id);
        let phantom = fake_graph
            .add_task(phantom_draft(&fake_epic.id), at())
            .unwrap();

        let handles: BTreeMap<RepoSlug, Box<dyn Store + Send>> = BTreeMap::from([(
            slug.clone(),
            Box::new(PoisonedStore { graph: fake_graph }) as Box<dyn Store + Send>,
        )]);
        let core = Arc::new(Mutex::new(CoreState { root, handles }));
        let server = TodoServer::with_core(core.clone(), None, None);
        assert!(core.lock().unwrap().handles.contains_key(&slug));

        let params = TaskAddParams {
            repo: Some(slug.to_string()),
            epic: epic.id.to_string(),
            wave: None,
            kind: TaskKindDto::Task,
            title: "one more".to_owned(),
            body: String::new(),
            status: StatusDto::Open,
            verify: Some("never".to_owned()),
            evidence: None,
            note: None,
            references: None,
            priority: None,
            until: None,
            estimate: None,
        };
        let result = {
            let mut state = server.lock_state();
            answer_task_add(&mut state, &params)
        };
        let error = result.expect_err("the poisoned append must fail the call");
        assert_eq!(error.code, "io");

        assert!(
            !core.lock().unwrap().handles.contains_key(&slug),
            "a non-domain write fault evicts the poisoned handle"
        );

        let state = server.lock_state();
        let source = state.resolve_read(&slug).unwrap();
        let graph = source.graph();
        assert_eq!(graph.tasks().count(), 0, "the phantom never reached disk");
        assert!(graph.task(&phantom.id).is_none());
    }
}
