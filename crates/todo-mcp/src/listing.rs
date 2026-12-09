//! The listing cluster's four read tools (§6, t35): `task_list` —
//! D16's annotated rows under its ANDed filters — and the three thin
//! listings `epic_list`, `decision_list` and `doc_list`. Thin
//! translations of the domain's §6 listing surfaces onto the wire,
//! each with one params struct denying unknown fields (§6.1's
//! consequence: an unrecognised argument is otherwise silently
//! dropped), a declared outputSchema (D15) and read-only annotations
//! (§6.3). No clock anywhere: all four are reads over caller-built
//! state, so every response is byte-deterministic against a fixed
//! fixture. The handover dump `graph_show` lives in [`dump`] (U115's
//! split out of this file).
//!
//! # The shapes
//!
//! `task_list`'s params take `repo` as an optional `String` (the
//! committed D8: absent means the configured default repo, an
//! explicit value always wins) and `epic` as a plain `String` parsed
//! with `FromStr` — a malformed value is
//! §6.1's `invalid` through the carrier before the store is touched
//! (the registry.rs/query.rs precedent) — `wave` is parsed the same
//! way and ANDs with `epic`; a wave the graph does not hold is
//! `unknown_id` — while `status` and `kind`
//! are typed enums: a wrong spelling is rmcp's own codeless argument
//! fault, not `invalid`, because the input schema itself enumerates
//! the closed set and a wrong enum value is an argument-shape fault
//! exactly like a wrong type (§6.1's consequence text: `invalid`
//! covers values this server parses, and the server never parses a
//! vocabulary spelling). The filters AND; an unsatisfiable
//! combination is an empty `Ok` list, and the only `Err` is
//! `unknown_id` for an unknown epic — all domain semantics, none
//! re-implemented.
//!
//! The thin listings answer id+title rows in the domain's own
//! ascending order: §6's tool table names no payload for them, and
//! the domain's module doc leaves the wire shape to this layer —
//! id+title is taken because §6's client flow needs the listing to
//! carry names an agent can show the user when a query needs an epic
//! chosen. No filters: §6 names filters for `task_list` alone.
//!
//! # The failure arm
//!
//! Every tool's failure arm is `Err(e) => Ok(error_carrier(&e.code,
//! &e.message))` over [`crate::ToolError`] — the one error-mapping
//! layer (lib.rs), converting store, domain and value faults. The
//! repo dimension resolves through `ServerState::resolve_read` under
//! the state lock — a handles hit borrows the held graph, a miss
//! reads lock-free (D19); the success arm serializes through the
//! shared `structured` helper, whose serializer fault bypasses the
//! carrier per the registry.rs precedent.

mod dump;

use std::str::FromStr;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ErrorData};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use todo_domain::{Blocker, EpicId, Status, TaskFilter, TaskKind, TaskRow, ValueError, WaveId};

use crate::dto::{DecisionStatusDto, PriorityDto, StatusDto, TaskKindDto};
use crate::{ServerState, TodoServer, ToolError, error_carrier, repo_of, structured};

// =================================================================
// The params structs
// =================================================================

/// `task_list`'s parameters (§6, D32): the repository, the optional
/// epic and wave scopes, and the three value filters — status, kind and
/// the deferred-scoped readiness — all ANDed by the domain.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct TaskListParams {
    /// The repository's stable slug key (§7): ASCII lowercase segments joined by single hyphens; the repo whose graph is queried; absent means the configured default repo; an explicit value always wins.
    pub repo: Option<String>,
    /// The optional epic filter (§6): the scope becomes that epic's tasks in their induced canonical order, e.g. `camera:E1`.
    pub epic: Option<String>,
    /// The optional wave filter (D32): only tasks in that wave, ANDed with the other filters, e.g. `camera:W2`.
    pub wave: Option<String>,
    /// The optional status filter: one of the six lifecycle statuses, ANDed with the other filters.
    pub status: Option<StatusDto>,
    /// The optional kind filter: one of task, gate, finding, debt, ANDed with the other filters.
    pub kind: Option<TaskKindDto>,
    /// The optional deferred-scoped readiness filter (§6): `true` keeps the deferred tasks whose every predecessor is finished, `false` the held ones.
    pub ready: Option<bool>,
}

/// `epic_list`'s parameters (§6): the repository whose epics are listed.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct EpicListParams {
    /// The repository's stable slug key (§7): ASCII lowercase segments joined by single hyphens; the repo whose graph is queried; absent means the configured default repo; an explicit value always wins.
    pub repo: Option<String>,
}

/// `decision_list`'s parameters (§6): the repository whose decisions are listed.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DecisionListParams {
    /// The repository's stable slug key (§7): ASCII lowercase segments joined by single hyphens; the repo whose graph is queried; absent means the configured default repo; an explicit value always wins.
    pub repo: Option<String>,
}

/// `doc_list`'s parameters (§6): the repository whose docs are listed.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DocListParams {
    /// The repository's stable slug key (§7): ASCII lowercase segments joined by single hyphens; the repo whose graph is queried; absent means the configured default repo; an explicit value always wins.
    pub repo: Option<String>,
}

// =================================================================
// The output DTOs
// =================================================================

/// `task_list`'s answer (§6, D16): the scope's rows in canonical order, each carrying its blocked-by annotation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct TaskListDto {
    /// The scope's rows, in §5.2 canonical order — the filtered subsequence, never re-sorted.
    pub tasks: Vec<TaskRowDto>,
}

/// One `task_list` row (§6, D16/D17/D32): the task's id, its blocked-by annotation, its priority and its wave — the domain's `TaskRow` mirrored, nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct TaskRowDto {
    /// The task this row is about, e.g. `camera:U7`.
    pub task: String,
    /// What holds the task back, per the domain's two-run rule: its own predecessors, then its epic's decision gates — each blocker carrying its current status.
    pub blocked_by: Vec<BlockerDto>,
    /// The task's agent-set priority (D17) — high, medium, low or null; display-only, never an ordering input.
    pub priority: Option<PriorityDto>,
    /// The task's wave membership (D32): the wave id, or null for a task outside every lane.
    pub wave: Option<String>,
}

impl From<TaskRow> for TaskRowDto {
    fn from(row: TaskRow) -> Self {
        Self {
            task: row.task.to_string(),
            blocked_by: row.blocked_by.iter().map(BlockerDto::from).collect(),
            priority: row.priority.map(PriorityDto::from),
            wave: row.wave.map(|wave| wave.to_string()),
        }
    }
}

/// One blocker of a `task_list` row: the node's id and its current status, tagged by kind — the store's own tagged-union spelling (`BlocksEdgeDto`'s `shape`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(tag = "shape", rename_all = "snake_case")]
pub(crate) enum BlockerDto {
    /// A task predecessor, at its current status.
    Task {
        /// The predecessor's id, e.g. `camera:U7`.
        id: String,
        /// The predecessor's current lifecycle status.
        status: StatusDto,
    },
    /// A decision gate — on the task itself or on its epic — at its current status.
    Decision {
        /// The decision's id, e.g. `camera:D3`.
        id: String,
        /// The decision's current status: open, signed or superseded.
        status: DecisionStatusDto,
    },
}

impl From<&Blocker> for BlockerDto {
    fn from(blocker: &Blocker) -> Self {
        match blocker {
            Blocker::Task { id, status } => Self::Task {
                id: id.to_string(),
                status: (*status).into(),
            },
            Blocker::Decision { id, status } => Self::Decision {
                id: id.to_string(),
                status: (*status).into(),
            },
        }
    }
}

/// `epic_list`'s answer (§6): the repo's epics as id+title rows, ascending by id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct EpicListDto {
    /// The repo's epics, ascending by id — registration order.
    pub epics: Vec<EpicRowDto>,
}

/// One `epic_list` row: the epic's id and title — the name an agent shows the user when a query needs an epic chosen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct EpicRowDto {
    /// The epic's id, e.g. `camera:E1`.
    pub id: String,
    /// The epic's short human title.
    pub title: String,
}

/// `decision_list`'s answer (§6): the repo's decisions as id+title rows, ascending by id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct DecisionListDto {
    /// The repo's decisions, ascending by id — creation order.
    pub decisions: Vec<DecisionRowDto>,
}

/// One `decision_list` row: the decision's id and title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct DecisionRowDto {
    /// The decision's id, e.g. `camera:D3`.
    pub id: String,
    /// The decision's short human title.
    pub title: String,
}

/// `doc_list`'s answer (§6): the repo's docs as id+title rows, ascending by id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct DocListDto {
    /// The repo's docs, ascending by id — registration order.
    pub docs: Vec<DocRowDto>,
}

/// One `doc_list` row: the doc's id and title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct DocRowDto {
    /// The doc's id, e.g. `camera:S1`.
    pub id: String,
    /// The doc's short human title.
    pub title: String,
}

// =================================================================
// The answer helpers — parse, resolve, query, convert
// =================================================================

/// Parses one id or slug parameter: a malformed value is §6.1's
/// `invalid` (U9's mapping of the domain's `ValueError`) before the
/// store is touched. The query cluster's own copy is private to its
/// file (a sha-pinned gate line there), so this is the listing
/// cluster's — a per-cluster copy, not a shared-surface change.
fn parse_value<T>(value: &str) -> Result<T, ToolError>
where
    T: FromStr<Err = ValueError>,
{
    T::from_str(value).map_err(ToolError::from)
}

/// `task_list`'s answer: parse, resolve, query, convert.
fn answer_task_list(
    state: &mut ServerState<'_>,
    params: &TaskListParams,
) -> Result<TaskListDto, ToolError> {
    let slug = repo_of(state, params.repo.as_deref())?;
    let epic = params
        .epic
        .as_deref()
        .map(parse_value::<EpicId>)
        .transpose()?;
    let wave = params
        .wave
        .as_deref()
        .map(parse_value::<WaveId>)
        .transpose()?;
    let filter = TaskFilter {
        epic,
        wave,
        status: params.status.map(Status::from),
        kind: params.kind.map(TaskKind::from),
        ready: params.ready,
    };
    let graph = state.resolve_read(&slug)?;
    let rows = graph.graph().task_list(&filter)?;
    Ok(TaskListDto {
        tasks: rows.into_iter().map(TaskRowDto::from).collect(),
    })
}

/// `epic_list`'s answer: parse, resolve, list, convert.
fn answer_epic_list(
    state: &mut ServerState<'_>,
    params: &EpicListParams,
) -> Result<EpicListDto, ToolError> {
    let slug = repo_of(state, params.repo.as_deref())?;
    let graph = state.resolve_read(&slug)?;
    let graph = graph.graph();
    // The None arm is unreachable: every id came off the graph's own
    // ascending accessor, which yields live nodes only.
    let epics = graph
        .epic_list()
        .into_iter()
        .filter_map(|id| {
            graph.epic(&id).map(|node| EpicRowDto {
                id: id.to_string(),
                title: node.title.clone(),
            })
        })
        .collect();
    Ok(EpicListDto { epics })
}

/// `decision_list`'s answer: parse, resolve, list, convert.
fn answer_decision_list(
    state: &mut ServerState<'_>,
    params: &DecisionListParams,
) -> Result<DecisionListDto, ToolError> {
    let slug = repo_of(state, params.repo.as_deref())?;
    let graph = state.resolve_read(&slug)?;
    let graph = graph.graph();
    // The None arm is unreachable: every id came off the graph's own
    // ascending accessor, which yields live nodes only.
    let decisions = graph
        .decision_list()
        .into_iter()
        .filter_map(|id| {
            graph.decision(&id).map(|node| DecisionRowDto {
                id: id.to_string(),
                title: node.title.clone(),
            })
        })
        .collect();
    Ok(DecisionListDto { decisions })
}

/// `doc_list`'s answer: parse, resolve, list, convert.
fn answer_doc_list(
    state: &mut ServerState<'_>,
    params: &DocListParams,
) -> Result<DocListDto, ToolError> {
    let slug = repo_of(state, params.repo.as_deref())?;
    let graph = state.resolve_read(&slug)?;
    let graph = graph.graph();
    // The None arm is unreachable: every id came off the graph's own
    // ascending accessor, which yields live nodes only.
    let docs = graph
        .doc_list()
        .into_iter()
        .filter_map(|id| {
            graph.doc(&id).map(|node| DocRowDto {
                id: id.to_string(),
                title: node.title.clone(),
            })
        })
        .collect();
    Ok(DocListDto { docs })
}

// =================================================================
// The tools
// =================================================================

#[tool_router(router = listing_router, vis = "pub(crate)")]
impl TodoServer {
    /// The task listing (§6): the scope's tasks in canonical order under the ANDed filters — epic, status, kind, deferred readiness — each row carrying its blocked-by annotation with every blocker's current status.
    #[tool(
        name = "task_list",
        output_schema = crate::schema::output_for_type::<TaskListDto>(),
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn task_list(
        &self,
        Parameters(params): Parameters<TaskListParams>,
    ) -> Result<CallToolResult, ErrorData> {
        // §8's serialization point: the guard is dropped at the end of
        // this sync body — no `.await` follows it.
        let mut state = self.lock_state();
        match answer_task_list(&mut state, &params) {
            Ok(output) => structured("task_list", output),
            Err(error) => Ok(error_carrier(&error.code, &error.message)),
        }
    }

    /// The repo's epics as id+title rows, ascending by id — the listing an agent shows the user when a query needs an epic chosen.
    #[tool(
        name = "epic_list",
        output_schema = crate::schema::output_for_type::<EpicListDto>(),
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn epic_list(
        &self,
        Parameters(params): Parameters<EpicListParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut state = self.lock_state();
        match answer_epic_list(&mut state, &params) {
            Ok(output) => structured("epic_list", output),
            Err(error) => Ok(error_carrier(&error.code, &error.message)),
        }
    }

    /// The repo's decisions as id+title rows, ascending by id.
    #[tool(
        name = "decision_list",
        output_schema = crate::schema::output_for_type::<DecisionListDto>(),
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn decision_list(
        &self,
        Parameters(params): Parameters<DecisionListParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut state = self.lock_state();
        match answer_decision_list(&mut state, &params) {
            Ok(output) => structured("decision_list", output),
            Err(error) => Ok(error_carrier(&error.code, &error.message)),
        }
    }

    /// The repo's docs as id+title rows, ascending by id.
    #[tool(
        name = "doc_list",
        output_schema = crate::schema::output_for_type::<DocListDto>(),
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn doc_list(
        &self,
        Parameters(params): Parameters<DocListParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut state = self.lock_state();
        match answer_doc_list(&mut state, &params) {
            Ok(output) => structured("doc_list", output),
            Err(error) => Ok(error_carrier(&error.code, &error.message)),
        }
    }
}
