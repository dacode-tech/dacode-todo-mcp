//! The wave family (§6, D32): `wave_add`/`wave_list`/`wave_update`,
//! the repo-scoped grouping for parallel work. A wave may span epics
//! and carries no timestamps; its status is descriptive and has no
//! closure discipline. The params mirror the domain's `WaveDraft` and
//! the store's `WavePatch` field-for-field, the update under RFC
//! 7386's reading — absent is untouched, a value replaces the field
//! whole; a wave's required strings cannot be cleared, only replaced.
//!
//! The cluster's shared conversion helpers live in `super`; a wave
//! add/update stamps one `time::now` read for the event line's audit
//! instant only — the node has no timestamp, so every answer here is
//! clock-free and golden-pinnable. The failure arm and the
//! annotations are the cluster's own: `error_carrier` over
//! [`crate::ToolError`], `open_world_hint = false`, and the declared
//! output schemas.

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ErrorData};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use todo_domain::{Status, WaveDraft, WaveId};
use todo_store::WavePatch;

use crate::dto::{ReferenceParam, StatusDto, WaveDto};
use crate::{ServerState, TodoServer, ToolError, error_carrier, repo_of, structured, time};

use super::{parse_value, references_of};

/// `wave_add`'s parameters (§6, D32): the wave's every field except the identity the graph allocates — a wave carries no timestamps.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct WaveAddParams {
    /// The repository's stable slug key (§7): ASCII lowercase segments joined by single hyphens; the repo whose graph gains the wave; absent means the configured default repo; an explicit value always wins.
    pub repo: Option<String>,
    /// Short human title.
    pub title: String,
    /// Longer prose description.
    pub description: String,
    /// Descriptive lifecycle status: open, in_work, blocked, deferred, closed or wontfix — no closure discipline.
    pub status: StatusDto,
    /// External references (D10); absent means the empty set.
    pub references: Option<Vec<ReferenceParam>>,
}

/// `wave_update`'s parameters (§6, D32): the patchable wave fields — an absent field is untouched, a value replaces it whole; a wave's strings cannot be cleared, only replaced.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct WaveUpdateParams {
    /// The repository's stable slug key (§7): ASCII lowercase segments joined by single hyphens; the repo whose graph holds the wave; absent means the configured default repo; an explicit value always wins.
    pub repo: Option<String>,
    /// The wave's id, e.g. `camera:W2`.
    pub wave: String,
    /// A new title; absent leaves the field untouched.
    pub title: Option<String>,
    /// A new description; absent leaves the field untouched.
    pub description: Option<String>,
    /// A new descriptive status; absent leaves the field untouched.
    pub status: Option<StatusDto>,
    /// A replacement reference set — the whole set, canonically sorted; absent leaves the field untouched.
    pub references: Option<Vec<ReferenceParam>>,
}

/// `wave_list`'s parameters (§6, D32): the repository whose waves are listed.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct WaveListParams {
    /// The repository's stable slug key (§7): ASCII lowercase segments joined by single hyphens; the repo whose graph is queried; absent means the configured default repo; an explicit value always wins.
    pub repo: Option<String>,
}

/// `wave_list`'s answer (§6, D32): the repo's waves as id+title rows, ascending by id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct WaveListDto {
    /// The repo's waves, ascending by id — creation order.
    pub waves: Vec<WaveRowDto>,
}

/// One `wave_list` row: the wave's id and title — the name an agent shows the user when a query needs a wave chosen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct WaveRowDto {
    /// The wave's id, e.g. `camera:W2`.
    pub id: String,
    /// The wave's short human title.
    pub title: String,
}

/// `wave_add`'s answer: parse, resolve, convert, stamp, add.
fn answer_wave_add(
    state: &mut ServerState<'_>,
    params: &WaveAddParams,
) -> Result<WaveDto, ToolError> {
    let slug = repo_of(state, params.repo.as_deref())?;
    let references = references_of(params.references.as_deref().unwrap_or(&[]))?;
    let draft = WaveDraft {
        title: params.title.clone(),
        description: params.description.clone(),
        status: Status::from(params.status),
        references,
    };
    let wave = state.write(&slug, |store| store.add_wave(draft, time::now()))?;
    Ok(WaveDto::from(&wave))
}

/// `wave_update`'s answer: parse, resolve, convert, stamp, patch.
fn answer_wave_update(
    state: &mut ServerState<'_>,
    params: &WaveUpdateParams,
) -> Result<WaveDto, ToolError> {
    let slug = repo_of(state, params.repo.as_deref())?;
    let wave = parse_value::<WaveId>(&params.wave)?;
    let references = params
        .references
        .as_deref()
        .map(references_of)
        .transpose()?;
    let patch = WavePatch {
        title: params.title.clone(),
        description: params.description.clone(),
        status: params.status.map(Status::from),
        references,
    };
    let wave = state.write(&slug, |store| store.update_wave(wave, time::now(), patch))?;
    Ok(WaveDto::from(&wave))
}

/// `wave_list`'s answer: parse, resolve, list, convert.
fn answer_wave_list(
    state: &mut ServerState<'_>,
    params: &WaveListParams,
) -> Result<WaveListDto, ToolError> {
    let slug = repo_of(state, params.repo.as_deref())?;
    let graph = state.resolve_read(&slug)?;
    let graph = graph.graph();
    let waves = graph
        .waves()
        .map(|wave| WaveRowDto {
            id: wave.id.to_string(),
            title: wave.title.clone(),
        })
        .collect();
    Ok(WaveListDto { waves })
}

#[tool_router(router = waves_router, vis = "pub(crate)")]
impl TodoServer {
    /// Add a wave: the graph allocates its id, and the response is the new state — a wave carries no timestamps, so the answer is fully deterministic.
    #[tool(
        name = "wave_add",
        output_schema = crate::schema::output_for_type::<WaveDto>(),
        annotations(open_world_hint = false)
    )]
    async fn wave_add(
        &self,
        Parameters(params): Parameters<WaveAddParams>,
    ) -> Result<CallToolResult, ErrorData> {
        // §8's serialization point: the guard is dropped at the end of
        // this sync body — no `.await` follows it.
        let mut state = self.lock_state();
        match answer_wave_add(&mut state, &params) {
            Ok(output) => structured("wave_add", output),
            Err(error) => Ok(error_carrier(&error.code, &error.message)),
        }
    }

    /// Patch a wave in place — absent fields untouched, given fields replaced whole; the status is descriptive — and answer with the new state.
    #[tool(
        name = "wave_update",
        output_schema = crate::schema::output_for_type::<WaveDto>(),
        annotations(open_world_hint = false)
    )]
    async fn wave_update(
        &self,
        Parameters(params): Parameters<WaveUpdateParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut state = self.lock_state();
        match answer_wave_update(&mut state, &params) {
            Ok(output) => structured("wave_update", output),
            Err(error) => Ok(error_carrier(&error.code, &error.message)),
        }
    }

    /// The repo's waves as id+title rows, ascending by id — the listing an agent shows the user when a query needs a wave chosen.
    #[tool(
        name = "wave_list",
        output_schema = crate::schema::output_for_type::<WaveListDto>(),
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn wave_list(
        &self,
        Parameters(params): Parameters<WaveListParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut state = self.lock_state();
        match answer_wave_list(&mut state, &params) {
            Ok(output) => structured("wave_list", output),
            Err(error) => Ok(error_carrier(&error.code, &error.message)),
        }
    }
}
