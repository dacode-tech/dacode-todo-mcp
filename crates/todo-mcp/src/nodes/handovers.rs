//! The handover family (§6, D33): `handover_add`/`handover_show`/
//! `handover_list`, the recorded session state keyed to a validated
//! `epic|wave` scope. One node per recording, so history is addressable;
//! `handover_show` answers the highest `H` id for its scope — the latest
//! recording is current — and `handover_list` answers every recording in
//! §10's `(scope kind, scope id, handover id)` order.
//!
//! The scope is exactly one of the `epic`/`wave` parameters: both or
//! neither is §6.1's `invalid` before either id is parsed, so the refusal
//! is deterministic; a malformed scope id is `invalid`, and a scope the
//! resolved graph cannot keep is the domain's own answer (`unknown_id` on
//! the show path, `unknown_id`/`orphan_not_allowed` on the add path).
//! The five named fields are required strings (§3 lists them as fields,
//! not options); the add stamps one `time::now` read for the node's
//! `created` and the event line's audit instant, exactly the task
//! writer's pattern — so the add answer is clock-carrying, while the two
//! reads are clock-free and golden-pinnable.

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ErrorData};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use todo_domain::{DomainError, EpicId, HandoverDraft, HandoverScope, WaveId};

use crate::dto::{HandoverDto, HandoverRowDto};
use crate::{ServerState, TodoServer, ToolError, error_carrier, repo_of, structured, time};

use super::parse_value;

/// `handover_add`'s parameters (§6, D33): the repo, exactly one scope and the five named session-state fields.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct HandoverAddParams {
    /// The repository's stable slug key (§7): ASCII lowercase segments joined by single hyphens; the repo whose graph gains the handover; absent means the configured default repo; an explicit value always wins.
    pub repo: Option<String>,
    /// The epic this recording is about, e.g. `camera:E1` — give exactly one of `epic` or `wave`.
    pub epic: Option<String>,
    /// The wave this recording is about, e.g. `camera:W2` — give exactly one of `epic` or `wave`.
    pub wave: Option<String>,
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
}

/// `handover_show`'s parameters (§6, D33): the repo and exactly one scope — the latest recording for it.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct HandoverShowParams {
    /// The repository's stable slug key (§7): ASCII lowercase segments joined by single hyphens; the repo whose graph is queried; absent means the configured default repo; an explicit value always wins.
    pub repo: Option<String>,
    /// The epic whose latest recording is shown, e.g. `camera:E1` — give exactly one of `epic` or `wave`.
    pub epic: Option<String>,
    /// The wave whose latest recording is shown, e.g. `camera:W2` — give exactly one of `epic` or `wave`.
    pub wave: Option<String>,
}

/// `handover_list`'s parameters (§6, D33): the repository whose recordings are listed.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct HandoverListParams {
    /// The repository's stable slug key (§7): ASCII lowercase segments joined by single hyphens; the repo whose graph is queried; absent means the configured default repo; an explicit value always wins.
    pub repo: Option<String>,
}

/// `handover_list`'s answer (§6, D33): the repo's recordings as id+scope+created rows, ascending by (scope kind, scope id, handover id).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct HandoverListDto {
    /// The repo's recordings, ascending by (scope kind, scope id, handover id) — §10's pinned order, never creation order.
    pub handovers: Vec<HandoverRowDto>,
}

/// Exactly one of `epic`/`wave` as the domain's scope: the shape check
/// runs first, so "both" and "neither" are one deterministic refusal
/// before either id is parsed.
fn scope_of(epic: Option<&str>, wave: Option<&str>) -> Result<HandoverScope, ToolError> {
    match (epic, wave) {
        (Some(epic), None) => Ok(HandoverScope::Epic {
            id: parse_value::<EpicId>(epic)?,
        }),
        (None, Some(wave)) => Ok(HandoverScope::Wave {
            id: parse_value::<WaveId>(wave)?,
        }),
        _ => Err(ToolError::invalid(
            "exactly one of `epic` or `wave` must be given",
        )),
    }
}

/// A scope's id spelling, for the `unknown_id` a missing recording names.
fn scope_id(scope: &HandoverScope) -> String {
    match scope {
        HandoverScope::Epic { id } => id.to_string(),
        HandoverScope::Wave { id } => id.to_string(),
    }
}

/// `handover_add`'s answer: resolve, scope, draft, stamp, add.
fn answer_handover_add(
    state: &mut ServerState<'_>,
    params: &HandoverAddParams,
) -> Result<HandoverDto, ToolError> {
    let slug = repo_of(state, params.repo.as_deref())?;
    let scope = scope_of(params.epic.as_deref(), params.wave.as_deref())?;
    let draft = HandoverDraft {
        scope,
        workspace: params.workspace.clone(),
        landed: params.landed.clone(),
        next_step: params.next_step.clone(),
        blocked_on: params.blocked_on.clone(),
        unverified: params.unverified.clone(),
    };
    let handover = state.write(&slug, |store| store.add_handover(draft, time::now()))?;
    Ok(HandoverDto::from(&handover))
}

/// `handover_show`'s answer: resolve, scope, latest recording, convert.
/// A scope with no recording is `unknown_id` naming the scope id — the
/// domain's own code for "no such node", never an empty answer.
fn answer_handover_show(
    state: &mut ServerState<'_>,
    params: &HandoverShowParams,
) -> Result<HandoverDto, ToolError> {
    let slug = repo_of(state, params.repo.as_deref())?;
    let scope = scope_of(params.epic.as_deref(), params.wave.as_deref())?;
    let graph = state.resolve_read(&slug)?;
    let handover = graph.graph().latest_handover(&scope).ok_or_else(|| {
        ToolError::from(DomainError::UnknownId {
            id: scope_id(&scope),
        })
    })?;
    Ok(HandoverDto::from(handover))
}

/// `handover_list`'s answer: resolve, list, sort by `(scope, id)`,
/// convert. The graph's accessor is ascending `H` id; §10's order is a
/// sort over the scope's `Ord` (kind, then typed id) and the handover id.
fn answer_handover_list(
    state: &mut ServerState<'_>,
    params: &HandoverListParams,
) -> Result<HandoverListDto, ToolError> {
    let slug = repo_of(state, params.repo.as_deref())?;
    let graph = state.resolve_read(&slug)?;
    let mut handovers: Vec<_> = graph.graph().handovers().collect();
    handovers.sort_by(|left, right| (&left.scope, &left.id).cmp(&(&right.scope, &right.id)));
    Ok(HandoverListDto {
        handovers: handovers.into_iter().map(HandoverRowDto::from).collect(),
    })
}

#[tool_router(router = handovers_router, vis = "pub(crate)")]
impl TodoServer {
    /// Record a handover against exactly one epic or wave scope: the graph allocates its id and stamps `created`, and the response is the new state.
    #[tool(
        name = "handover_add",
        output_schema = crate::schema::output_for_type::<HandoverDto>(),
        annotations(open_world_hint = false)
    )]
    async fn handover_add(
        &self,
        Parameters(params): Parameters<HandoverAddParams>,
    ) -> Result<CallToolResult, ErrorData> {
        // §8's serialization point: the guard is dropped at the end of
        // this sync body — no `.await` follows it.
        let mut state = self.lock_state();
        match answer_handover_add(&mut state, &params) {
            Ok(output) => structured("handover_add", output),
            Err(error) => Ok(error_carrier(&error.code, &error.message)),
        }
    }

    /// The latest handover recorded against one epic or wave scope — the current state a cold session reads first.
    #[tool(
        name = "handover_show",
        output_schema = crate::schema::output_for_type::<HandoverDto>(),
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn handover_show(
        &self,
        Parameters(params): Parameters<HandoverShowParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut state = self.lock_state();
        match answer_handover_show(&mut state, &params) {
            Ok(output) => structured("handover_show", output),
            Err(error) => Ok(error_carrier(&error.code, &error.message)),
        }
    }

    /// The repo's handovers as id+scope+created rows, ascending by (scope kind, scope id, handover id).
    #[tool(
        name = "handover_list",
        output_schema = crate::schema::output_for_type::<HandoverListDto>(),
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn handover_list(
        &self,
        Parameters(params): Parameters<HandoverListParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut state = self.lock_state();
        match answer_handover_list(&mut state, &params) {
            Ok(output) => structured("handover_list", output),
            Err(error) => Ok(error_carrier(&error.code, &error.message)),
        }
    }
}
