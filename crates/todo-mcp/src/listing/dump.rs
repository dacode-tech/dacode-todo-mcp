//! The listing cluster's handover dump (U115's split out of the
//! cluster's home file): `graph_show`, §6.2's handover dump — a thin
//! translation of the domain's dump surfaces onto the wire, with one
//! params struct denying unknown fields (§6.1's consequence: an
//! unrecognised argument is otherwise silently dropped), a declared
//! outputSchema (D15) and read-only annotations (§6.3). No clock
//! anywhere: a read over caller-built state, so every response is
//! byte-deterministic against a fixed fixture.
//!
//! `graph_show`'s `repo` is optional **as §6.2 signs it** — absent
//! means every registered repo in sorted-slug order, which is not the
//! default-slug case and never becomes it. The dump is one answer
//! shape for all three scopes: per repo, the repo node, the epic
//! groups (ascending epic id, each group's tasks in that epic's
//! induced canonical order), the decisions and the docs (ascending);
//! per node, exactly the adjacency fields that can be non-empty for
//! it — every edge visible from both endpoints, no edge table. The
//! epic scope's decision set is the domain's own gate-set surface
//! (`Graph::gating_decisions_of_epic`), never re-derived here. The
//! wave scope's `handover` is the latest recording for that wave
//! (D33) and null elsewhere — §6.2 names the wave's handover alone.
//! The flattened node fields serialize first, in the node's
//! declaration order, then the outer struct's own fields — D14's pin
//! holding by construction under `preserve_order`.
//!
//! # The failure arm
//!
//! The tool's failure arm is `Err(e) => Ok(error_carrier(&e.code,
//! &e.message))` over [`crate::ToolError`] — the one error-mapping
//! layer (lib.rs), converting store, domain and value faults. The
//! repo dimension resolves through `ServerState::resolve_read` under
//! the state lock — a handles hit borrows the held graph, a miss
//! reads lock-free (D19); the success arm serializes through the
//! shared `structured` helper, whose serializer fault bypasses the
//! carrier per the registry.rs precedent.

use std::collections::BTreeSet;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ErrorData};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use todo_domain::{
    BlockEnd, Decision, DomainError, Epic, EpicId, Graph, HandoverScope, RepoSlug, Task, TaskId,
    WaveId,
};
use todo_store::Registry;

use crate::dto::{DecisionDto, DocDto, EpicDto, HandoverDto, RepoDto, TaskDto, WaveDto};
use crate::{ServerState, TodoServer, ToolError, error_carrier, structured};

use super::parse_value;

// =================================================================
// The params struct
// =================================================================

/// `graph_show`'s parameters (§6.2): the dump's scope — neither
/// parameter dumps every registered repo, `repo` alone dumps that
/// repo, and `epic` (with or without an explicit `repo`, which is
/// authoritative when both are given) dumps that epic's subtree plus
/// the decisions gating it.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct GraphShowParams {
    /// The optional repository scope (§6.2): absent means every registered repo in sorted-slug order — the all-repos dump, not the default-slug case, which never applies to this tool.
    pub repo: Option<String>,
    /// The optional epic scope (§6.2): that epic's subtree plus its gating decisions; with `repo` also given, the explicit repo is authoritative.
    pub epic: Option<String>,
    /// The optional wave scope (D32): that wave's member tasks grouped under their epics plus the wave node; with `repo`/`epic` also given they narrow it.
    pub wave: Option<String>,
}

// =================================================================
// The output DTOs
// =================================================================

/// `graph_show`'s answer (§6.2): the dump — one answer shape for all three scopes; the scope changes the array's contents, never the schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct GraphShowDto {
    /// The dumped repositories, in sorted-slug order — one entry for the repo and epic scopes, every registered repo for the all-repos scope.
    pub repos: Vec<RepoDumpDto>,
}

/// One repo's half of the dump (§6.2): the repo node, its epic groups, its decisions, its docs, its waves and the wave scope's handover.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct RepoDumpDto {
    /// The repo node itself — the handover context: where the checkout lives.
    pub repo: RepoDto,
    /// The repo's epic groups, ascending by epic id; the epic scope holds the one group.
    pub epics: Vec<EpicGroupDto>,
    /// The repo's decisions, ascending by id, each with the tasks and epics it gates; the epic and wave scopes hold their gate sets alone.
    pub decisions: Vec<DecisionNodeDto>,
    /// The repo's docs, ascending by id; the epic scope holds none — a doc has no epic field.
    pub docs: Vec<DocDto>,
    /// The waves in scope, ascending by id: every wave for the repo scope, the waves with a member in the epic scope, and the one wave for the wave scope (D32).
    pub waves: Vec<WaveDto>,
    /// The latest handover recorded for the wave scope (D33), or null for the repo and epic scopes — §6.2 names the wave's handover alone.
    pub handover: Option<HandoverDto>,
}

/// One epic group of the dump (§6.2): the epic node, its own gating decisions, and its tasks in the epic's induced canonical order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct EpicGroupDto {
    /// The epic node's every field, flattened into the group — the node's declaration order first, then the group's own fields.
    #[serde(flatten)]
    pub epic: EpicDto,
    /// The epic's own gating decisions, as decision ids, ascending — the `decision→epic` edges.
    pub blocked_by: Vec<String>,
    /// The epic's tasks, in that epic's induced canonical order (§5.2).
    pub tasks: Vec<TaskNodeDto>,
}

/// One task node of the dump (§6.2): the task's every field, flattened, plus its adjacency — every edge visible from both endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct TaskNodeDto {
    /// The task node's every field, flattened into the entry — the node's declaration order first, then the adjacency fields.
    #[serde(flatten)]
    pub task: TaskDto,
    /// What holds the task back, as ids: its own predecessors then its epic's decision gates, the two-run order preserved, statuses dropped.
    pub blocked_by: Vec<String>,
    /// The task's direct `blocks` successors, as ids, ascending — a task's successors are tasks.
    pub blocks: Vec<String>,
    /// The tasks this task carries a `relates` annotation with, as ids, ascending.
    pub relates: Vec<String>,
}

/// One decision node of the dump (§6.2): the dossier's every field, flattened, plus the tasks and epics it gates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct DecisionNodeDto {
    /// The decision node's every field, flattened into the entry — the node's declaration order first, then the adjacency field.
    #[serde(flatten)]
    pub decision: DecisionDto,
    /// The tasks and epics this decision gates, as ids — task targets ascending, then epic targets, the endpoint order every adjacency list in the domain is documented in (§8).
    pub blocks: Vec<String>,
}

// =================================================================
// The answer helpers — parse, resolve, query, convert
// =================================================================

/// `graph_show`'s answer: parse both parameters (repo then epic, both
/// before any resolve — malformed values are `invalid` first), then
/// the three scopes of §6.2 — the epic scope (an explicit repo is
/// authoritative; alone, the repo is derived from the epic id), the
/// repo scope, and the all-repos scope.
fn answer_graph_show(
    state: &mut ServerState<'_>,
    params: &GraphShowParams,
) -> Result<GraphShowDto, ToolError> {
    let repo = params
        .repo
        .as_deref()
        .map(parse_value::<RepoSlug>)
        .transpose()?;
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
    if let Some(wave) = wave.as_ref() {
        let slug = match repo.as_ref() {
            Some(slug) => slug.clone(),
            None => wave.repo().clone(),
        };
        let graph = state.resolve_read(&slug)?;
        let dump = wave_scope_dump(graph.graph(), wave, epic.as_ref())?;
        Ok(GraphShowDto { repos: vec![dump] })
    } else if let Some(epic) = epic.as_ref() {
        let slug = match repo.as_ref() {
            Some(slug) => slug.clone(),
            None => epic.repo().clone(),
        };
        let graph = state.resolve_read(&slug)?;
        let dump = epic_scope_dump(graph.graph(), epic)?;
        Ok(GraphShowDto { repos: vec![dump] })
    } else if let Some(slug) = repo.as_ref() {
        let graph = state.resolve_read(slug)?;
        Ok(GraphShowDto {
            repos: vec![repo_scope_dump(graph.graph())?],
        })
    } else {
        // The all-repos scope: every registered repo, sorted by slug —
        // the registry's set (§6.2), read one by one lock-free on a
        // handles miss (D19), never a cold open and never an arming.
        let registry = Registry::load(&state.core.root)?;
        let mut repos = Vec::new();
        for slug in registry.slugs() {
            let graph = state.resolve_read(slug)?;
            repos.push(repo_scope_dump(graph.graph())?);
        }
        Ok(GraphShowDto { repos })
    }
}

/// The repo-scoped dump (§6.2): the repo node, every epic group
/// (ascending epic id, each group's tasks in that epic's induced
/// canonical order), every decision and every doc (ascending).
fn repo_scope_dump(graph: &Graph) -> Result<RepoDumpDto, ToolError> {
    let epics = graph
        .epics()
        .map(|node| epic_group(graph, node))
        .collect::<Result<Vec<_>, _>>()?;
    let decisions = graph
        .decisions()
        .map(|node| decision_node(graph, node))
        .collect();
    let docs = graph.docs().map(DocDto::from).collect();
    let waves = graph.waves().map(WaveDto::from).collect();
    Ok(RepoDumpDto {
        repo: RepoDto::from(graph.repo()),
        epics,
        decisions,
        docs,
        waves,
        handover: None,
    })
}

/// The epic-scoped dump (§6.2): the repo node, the one epic group,
/// the gate set as decision nodes, and no docs — a doc has no epic
/// field.
fn epic_scope_dump(graph: &Graph, epic: &EpicId) -> Result<RepoDumpDto, ToolError> {
    // The gate set first: its derivation rejects an epic this graph
    // does not hold with the domain's own `unknown_id` — the epic
    // scope's membership check.
    let gates = graph.gating_decisions_of_epic(epic)?;
    // Unreachable in practice — the derivation above rejected an
    // unheld epic — but the error is the domain's own answer for the
    // same state, not a forged one.
    let node = graph.epic(epic).ok_or_else(|| {
        ToolError::from(DomainError::UnknownId {
            id: epic.to_string(),
        })
    })?;
    let group = epic_group(graph, node)?;
    // Every gate id came off an adjacency list whose edges require
    // live endpoints, so the lookup cannot miss; a miss drops the node
    // rather than inventing one (the domain's own discipline).
    let decisions = gates
        .iter()
        .filter_map(|id| graph.decision(id))
        .map(|node| decision_node(graph, node))
        .collect();
    let waves = graph
        .waves()
        .filter(|wave| {
            graph
                .tasks_of_wave(&wave.id)
                .iter()
                .any(|task| &task.epic == epic)
        })
        .map(WaveDto::from)
        .collect();
    Ok(RepoDumpDto {
        repo: RepoDto::from(graph.repo()),
        epics: vec![group],
        decisions,
        docs: Vec::new(),
        waves,
        handover: None,
    })
}

/// One epic group of the dump (§6.2): the epic node, its own gating
/// decisions, and its tasks in the epic's induced canonical order.
/// The order derivation cannot fail for an epic the graph holds —
/// both callers hold it — but the propagated error is the domain's
/// own answer, not a forged one.
fn epic_group(graph: &Graph, node: &Epic) -> Result<EpicGroupDto, ToolError> {
    epic_group_filtered(graph, node, |_| true)
}

/// [`epic_group`] over an epic's task subset: the tasks in the epic's
/// induced canonical order that `include` accepts — the wave scope's
/// grouping (its members still grouped under their epics, D32).
fn epic_group_filtered(
    graph: &Graph,
    node: &Epic,
    include: impl Fn(&TaskId) -> bool,
) -> Result<EpicGroupDto, ToolError> {
    let order = graph.canonical_order_of_epic(&node.id)?;
    Ok(EpicGroupDto {
        epic: EpicDto::from(node),
        blocked_by: end_ids(graph.blocked_by(&BlockEnd::Epic(node.id.clone()))),
        // The order emits only ids of tasks this graph holds (the
        // domain's own state-space argument), so the lookup cannot
        // miss; a miss drops the task rather than inventing a node.
        tasks: order
            .iter()
            .filter(|id| include(id))
            .filter_map(|id| graph.task(id))
            .map(|task| task_node(graph, task))
            .collect(),
    })
}

/// The wave-scoped dump (§6.2, D32): the wave node, its member tasks
/// grouped under their epics in each epic's induced canonical order,
/// the decisions gating those members (the explicit epic's gates
/// included) and the wave's latest handover (D33); docs stay out — a
/// doc has no wave or epic field.
fn wave_scope_dump(
    graph: &Graph,
    wave: &WaveId,
    epic_filter: Option<&EpicId>,
) -> Result<RepoDumpDto, ToolError> {
    let node = graph.wave(wave).ok_or_else(|| {
        ToolError::from(DomainError::UnknownId {
            id: wave.to_string(),
        })
    })?;
    if let Some(epic) = epic_filter
        && graph.epic(epic).is_none()
    {
        return Err(ToolError::from(DomainError::UnknownId {
            id: epic.to_string(),
        }));
    }
    let members: Vec<&Task> = graph
        .tasks_of_wave(&node.id)
        .into_iter()
        .filter(|task| epic_filter.is_none_or(|epic| &task.epic == epic))
        .collect();
    let epic_ids: BTreeSet<EpicId> = members.iter().map(|task| task.epic.clone()).collect();
    let member_ids: BTreeSet<TaskId> = members.iter().map(|task| task.id.clone()).collect();
    let mut epics = Vec::with_capacity(epic_ids.len());
    for epic in epic_ids {
        let Some(node) = graph.epic(&epic) else {
            continue;
        };
        epics.push(epic_group_filtered(graph, node, |id| {
            member_ids.contains(id)
        })?);
    }
    let decisions = graph
        .gating_decisions_of_wave(wave, epic_filter)?
        .iter()
        .filter_map(|id| graph.decision(id))
        .map(|node| decision_node(graph, node))
        .collect();
    Ok(RepoDumpDto {
        repo: RepoDto::from(graph.repo()),
        epics,
        decisions,
        docs: Vec::new(),
        waves: vec![WaveDto::from(node)],
        handover: graph
            .latest_handover(&HandoverScope::Wave {
                id: node.id.clone(),
            })
            .map(HandoverDto::from),
    })
}

/// One task node of the dump: the task's every field plus its
/// adjacency — `blocked_by` from the domain's two-run rule with the
/// statuses dropped, `blocks` and `relates` from the graph's own
/// adjacency surfaces.
fn task_node(graph: &Graph, task: &Task) -> TaskNodeDto {
    TaskNodeDto {
        task: TaskDto::from(task),
        blocked_by: graph
            .blockers_of(&task.id)
            .into_iter()
            .map(|blocker| BlockEnd::from(blocker).to_string())
            .collect(),
        blocks: task_successor_ids(graph.blocks(&BlockEnd::Task(task.id.clone()))),
        relates: graph
            .relates_of(&task.id)
            .iter()
            .map(ToString::to_string)
            .collect(),
    }
}

/// One decision node of the dump: the dossier plus the tasks and
/// epics it gates.
fn decision_node(graph: &Graph, node: &Decision) -> DecisionNodeDto {
    DecisionNodeDto {
        decision: DecisionDto::from(node),
        blocks: end_ids(graph.blocks(&BlockEnd::Decision(node.id.clone()))),
    }
}

/// `BlockEnd`s as id strings — the epic's `blocked_by` (only
/// decisions target an epic) and the decision's `blocks` (tasks and
/// epics), where every arm that can occur maps.
fn end_ids(ends: Vec<BlockEnd>) -> Vec<String> {
    ends.into_iter().map(|end| end.to_string()).collect()
}

/// A task's `blocks` successors as id strings — a task's out-edges
/// are `TaskToTask` only (§5.1), so the `Epic`/`Decision` arms are
/// unreachable and skip rather than map (query.rs's `blocker_id`
/// discipline).
fn task_successor_ids(ends: Vec<BlockEnd>) -> Vec<String> {
    ends.into_iter()
        .filter_map(|end| match end {
            BlockEnd::Task(id) => Some(id.to_string()),
            BlockEnd::Decision(_) | BlockEnd::Epic(_) => None,
        })
        .collect()
}

// =================================================================
// The tool
// =================================================================

#[tool_router(router = dump_router, vis = "pub(crate)")]
impl TodoServer {
    /// The handover dump (§6.2): every registered repo, one repo, or one epic's subtree plus its gating decisions — nodes grouped by epic in canonical order, each carrying its blocked-by/blocks adjacency.
    #[tool(
        name = "graph_show",
        output_schema = crate::schema::output_for_type::<GraphShowDto>(),
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn graph_show(
        &self,
        Parameters(params): Parameters<GraphShowParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let mut state = self.lock_state();
        match answer_graph_show(&mut state, &params) {
            Ok(output) => structured("graph_show", output),
            Err(error) => Ok(error_carrier(&error.code, &error.message)),
        }
    }
}
