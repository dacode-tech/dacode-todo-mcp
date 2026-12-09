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
//! Six files since U78's and U111's file-size splits, the render
//! tree's family shape: this one is the cluster's home — the shared
//! conversion helpers and the epic pair (the task pair carries §15's
//! closure routing and lives in `tasks`); `decisions` the decision
//! pair, `docs` the doc trio, `waves` the wave trio, `handovers` the
//! handover trio, each with its own router merged into the server's
//! one map (state.rs's `merged_router` — the split is wire-invisible).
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
//! deterministic and golden-pinnable, while the stamped writers — the
//! task pair in `tasks`, the rest in their family files — embed the
//! instant and assert in-test around the extracted stamp (stated where
//! the next writer task reads it: the write suite's module doc).
//!
//! # The shapes
//!
//! The add params mirror the domain drafts field-for-field (§6):
//! enums as the `dto/vocab.rs` mirrors, ids and slugs as plain `String`s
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
//! The update params mirror the store's patch DTOs (`event/patch.rs`:
//! `TaskPatch` and its sibling DTOs) field-for-field with wire
//! types, so the semantics a client sees are the semantics the log
//! records: RFC 7386 three-state — a field absent is untouched,
//! `null` clears an optional one, a value replaces it whole. The
//! three-state fields deserialize through a server-local
//! [`double_option`] (the store's own `event/patch.rs` precedent is
//! module-private there, so this is a copy, not a lift; the semantics
//! are pinned by the tests, not by shared code). `task_update`'s `epic`
//! is a plain `Option` — a reparenting cannot be "cleared" — and maps
//! straight onto `TaskPatch::epic` (§5.1: reparenting is a validated
//! update, no separate verb, in the log or on the wire).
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
//! layer (lib.rs). The write tools carry no `read_only_hint` (they are
//! writes — the annotation is absent, not `false`-asserted) and
//! `open_world_hint = false` (they touch only the local store), and
//! each declares its `output_schema` (the committed D15: the node
//! DTOs, all existing in `dto.rs`). The state lock is taken and
//! dropped inside the sync body (§8, the lib module doc's rule — no
//! `.await` after acquisition).

mod decisions;
mod docs;
mod handovers;
mod tasks;
mod waves;

use std::str::FromStr;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ErrorData};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer};
use todo_domain::{EpicDraft, EpicId, Reference, ReferenceKind, References, Status, ValueError};

use todo_store::EpicPatch;

use crate::dto::{EpicDto, ReferenceParam, StatusDto};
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
/// store's `event/patch.rs` runs the identical copy module-privately (a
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
}
