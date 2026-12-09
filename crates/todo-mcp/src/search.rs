//! The search cluster (§6.5, D34): `search` — one read-only tool over
//! the repository's tasks and handovers, a thin translation of the
//! domain's [`SearchQuery`] and [`Graph::search`](todo_domain::Graph::search).
//!
//! # The shapes
//!
//! The params deny unknown fields (the §6.1 consequence every cluster
//! shares), take `repo` as an optional `String` (D8's default-repo
//! case), parse `epic` and `wave` through `FromStr` so a malformed value
//! is §6.1's `invalid` before the store is touched, and take `status`
//! and `kind` as the typed enums — a wrong spelling is rmcp's own
//! codeless argument fault, exactly the `task_list` boundary. `scope` is
//! a typed three-value enum defaulting to `all`; `limit` is the optional
//! count field, defaulting to 20 at this layer and capped at 200 by the
//! domain (a value, never an error).
//!
//! The pattern is compiled **before** the repo resolves: the domain's
//! [`SearchQuery::compile`] strips the optional `field:` token and parses
//! the Rust `regex` pattern, so an invalid pattern is a deterministic
//! `invalid` argument fault naming the engine's parse error regardless of
//! whether the named repo exists.
//!
//! The answer is one `hits` array — tasks in §5.2 canonical order, then
//! handovers by `(scope kind, scope id, handover id)` — each hit carrying
//! its id, kind, handover scope (handovers only: the key is absent for
//! tasks, not null), matched fields in canonical order and one bounded
//! snippet. No clock, no relevance ranking: every response is
//! byte-deterministic against a fixed fixture.
//!
//! # The failure arm
//!
//! The tool is a read: it resolves through [`ServerState::resolve_read`]
//! (D19 — a handles hit borrows the held graph, a miss reads lock-free)
//! and never writes. Every failure goes through the one mapping layer,
//! `Err(e) => Ok(error_carrier(&e.code, &e.message))` over
//! [`crate::ToolError`], and the success arm serializes through the
//! shared `structured` helper.

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ErrorData};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use todo_domain::{
    EpicId, SearchFilter, SearchHit, SearchHitKind, SearchQuery, SearchScope, Status, TaskKind,
    WaveId,
};

use crate::dto::{HandoverScopeDto, StatusDto, TaskKindDto};
use crate::{ServerState, TodoServer, ToolError, error_carrier, repo_of, structured};

/// `search`'s wire default when `limit` is absent (§6.5): the domain
/// always sees an explicit limit, and its own cap remains the ceiling.
const DEFAULT_LIMIT: u64 = 20;

/// `search`'s `scope` parameter (§6.5): `tasks`, `handovers` or `all`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum SearchScopeDto {
    /// The task half alone.
    Tasks,
    /// The handover half alone.
    Handovers,
    /// Both halves, tasks first — the default.
    #[default]
    All,
}

impl From<SearchScopeDto> for SearchScope {
    fn from(scope: SearchScopeDto) -> Self {
        match scope {
            SearchScopeDto::Tasks => Self::Tasks,
            SearchScopeDto::Handovers => Self::Handovers,
            SearchScopeDto::All => Self::All,
        }
    }
}

/// `search`'s parameters (§6.5, D34): the repo, the required pattern and
/// the optional scope, filters and limit — all ANDed by the domain.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SearchParams {
    /// The repository's stable slug key (§7): ASCII lowercase segments joined by single hyphens; the repo whose graph is queried; absent means the configured default repo; an explicit value always wins.
    pub repo: Option<String>,
    /// The Rust `regex` pattern — unanchored, case-sensitive by default, inline flags available (`(?i)`); an optional leading `title:`, `body:`, `note:`, `evidence:`, `ref:`, `id:`, `workspace:`, `landed:`, `next_step:`, `blocked_on:` or `unverified:` narrows it to that field.
    pub query: String,
    /// Which half to search: tasks, handovers or all (the default).
    pub scope: Option<SearchScopeDto>,
    /// The optional epic filter: tasks of that epic and epic-scoped handovers for it, e.g. `camera:E1`.
    pub epic: Option<String>,
    /// The optional wave filter (D32): tasks in that wave and wave-scoped handovers for it, ANDed with `epic`, e.g. `camera:W2`.
    pub wave: Option<String>,
    /// The optional task status filter; it never touches the handover half.
    pub status: Option<StatusDto>,
    /// The optional task kind filter; it never touches the handover half.
    pub kind: Option<TaskKindDto>,
    /// How many hits the answer holds at most, capped at 200; absent means 20.
    #[serde(default)]
    #[schemars(schema_with = "crate::schema::optional_u64")]
    pub limit: Option<u64>,
}

/// `search`'s answer (§6.5): one hits array, tasks then handovers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct SearchDto {
    /// The hits, tasks in canonical order followed by handovers in (scope kind, scope id, handover id) order — never ranked by match quality.
    pub hits: Vec<SearchHitDto>,
}

/// One `search` hit (§6.5): the node's identity, its kind, the handover scope (handovers only), the matched fields and one bounded snippet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub(crate) struct SearchHitDto {
    /// The node's canonical id, e.g. `camera:U7` or `camera:H2`.
    pub id: String,
    /// Whether the hit is a task or a handover.
    pub kind: SearchKindDto,
    /// The handover's epic-or-wave scope — present for handovers only, absent for tasks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<HandoverScopeDto>,
    /// The matched fields, in the kind's canonical order: tasks `title`, `body`, `note`, `evidence`, `ref`, `id`; handovers `workspace`, `landed`, `next_step`, `blocked_on`, `unverified`, `id`.
    pub fields: Vec<String>,
    /// One bounded snippet, at most 120 characters, from the first matched field in canonical order; a clipped end carries `…`.
    pub snippet: String,
}

/// The wire spelling of a hit's kind (§6.5): `task` or `handover`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub(crate) enum SearchKindDto {
    /// A task hit.
    Task,
    /// A handover hit.
    Handover,
}

impl From<SearchHitKind> for SearchKindDto {
    fn from(kind: SearchHitKind) -> Self {
        match kind {
            SearchHitKind::Task => Self::Task,
            SearchHitKind::Handover => Self::Handover,
        }
    }
}

impl From<&SearchHit> for SearchHitDto {
    fn from(hit: &SearchHit) -> Self {
        Self {
            id: hit.id.clone(),
            kind: hit.kind.into(),
            scope: hit.scope.as_ref().map(HandoverScopeDto::from),
            fields: hit
                .fields
                .iter()
                .map(|field| field.as_str().to_owned())
                .collect(),
            snippet: hit.snippet.clone(),
        }
    }
}

/// `search`'s answer: parse the filters, compile the pattern before the
/// repo resolves, then evaluate the pure query over the resolved graph.
fn answer_search(
    state: &mut ServerState<'_>,
    params: &SearchParams,
) -> Result<SearchDto, ToolError> {
    let filter = SearchFilter {
        epic: params
            .epic
            .as_deref()
            .map(str::parse::<EpicId>)
            .transpose()?,
        wave: params
            .wave
            .as_deref()
            .map(str::parse::<WaveId>)
            .transpose()?,
        status: params.status.map(Status::from),
        kind: params.kind.map(TaskKind::from),
    };
    let scope = params.scope.unwrap_or_default();
    // §6.5's fault order: the pattern is an argument, compiled before
    // the repo dimension can fail, so an invalid regex always answers
    // the same `invalid` carrier.
    let query = SearchQuery::compile(&params.query, scope.into(), filter)?;
    let slug = repo_of(state, params.repo.as_deref())?;
    let graph = state.resolve_read(&slug)?;
    let limit = params.limit.unwrap_or(DEFAULT_LIMIT);
    let hits = graph.graph().search(&query, limit)?;
    Ok(SearchDto {
        hits: hits.iter().map(SearchHitDto::from).collect(),
    })
}

#[tool_router(router = search_router, vis = "pub(crate)")]
impl TodoServer {
    /// Repository-scoped search over open and closed tasks and recorded handovers: a Rust `regex` pattern (linear-time; lookaround and backreferences are not supported), an optional leading field prefix (title:, body:, note:, evidence:, ref:, id:, workspace:, landed:, next_step:, blocked_on:, unverified:), optional epic, wave, status and kind filters, canonical order, bounded snippets and a cap.
    #[tool(
        name = "search",
        output_schema = crate::schema::output_for_type::<SearchDto>(),
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn search(
        &self,
        Parameters(params): Parameters<SearchParams>,
    ) -> Result<CallToolResult, ErrorData> {
        // §8's serialization point: the guards drop at the end of this
        // sync body — no `.await` follows them.
        let mut state = self.lock_state();
        match answer_search(&mut state, &params) {
            Ok(output) => structured("search", output),
            Err(error) => Ok(error_carrier(&error.code, &error.message)),
        }
    }
}
