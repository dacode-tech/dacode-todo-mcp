//! The task family (§6, U111's split out of the mutation cluster's
//! home file): `task_add`/`task_update`, the pair the closure
//! discipline sits on. The params mirror the domain's `TaskDraft` and
//! the store's `TaskPatch` field-for-field (§6), the update params
//! under RFC 7386's three-state reading — absent is untouched, `null`
//! clears an optional field (`verify`, `evidence`, `note`, `priority`,
//! `until`, `wave`), a value replaces it whole — through the cluster's
//! shared [`super::double_option`]; `task_update`'s `epic` is a plain
//! `Option` because a reparenting cannot be cleared (§5.1). `verify`,
//! `evidence` and `note` are optional parameters whose absence is a
//! domain error with its §6.1 code — never schema-required fields (the
//! home file's closure discipline). The shared conversion helpers live
//! in the cluster's home (`super`), and each tool stamps one
//! `time::now` read.
//!
//! `task_update` is also §15's closure call (D24): on a closing patch
//! over a rewards-enabled root the answer routes through the store's
//! `close_task` (the actual size riding its parameter, never a task
//! patch field) and gains the reward line and, on a trigger, the
//! reflection question; every other patch is the raw `update_task`
//! path and answers the plain task state, byte-identical to the
//! pre-E13 wire. The line, the questions and the trigger detection
//! live in `crate::rewards` (this family renders; that module computes
//! nothing the store did not report). `task_add`'s `estimate` is
//! wire-write-only by the same signed shape: §15's wire paragraph
//! names the input alone, and the task DTOs' bytes are the goldens' to
//! keep. The failure arm and the annotations are the cluster's own:
//! `error_carrier` over [`crate::ToolError`], `open_world_hint =
//! false`, the `TaskDto` and `TaskUpdateDto` output schemas.

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ErrorData};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use todo_domain::{Date, EpicId, Priority, Size, Status, TaskDraft, TaskId, TaskKind, WaveId};

use todo_store::TaskPatch;

use crate::dto::{
    PriorityDto, ReferenceParam, SizeDto, StatusDto, TaskDto, TaskKindDto, TaskUpdateDto,
};
use crate::rewards::{
    epic_complete, milestone_of, milestone_question, reward_line, threshold_question,
};
use crate::{ServerState, TodoServer, ToolError, error_carrier, repo_of, structured, time};

use super::{double_option, parse_value, references_of};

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

#[tool_router(router = tasks_router, vis = "pub(crate)")]
impl TodoServer {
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
        BlocksEdge, Decision, DecisionDraft, DecisionId, Doc, DocDraft, DocId, Epic, EpicDraft,
        Graph, Handover, HandoverDraft, References, Repo, RepoSlug, Task, Timestamp, Wave,
        WaveDraft,
    };
    use todo_store::{
        Compaction, DataRoot, DecisionPatch, DocPatch, EpicPatch, ReflectionTrigger, RewardsTotals,
        Store, StoreError, TaskClosure, WavePatch,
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
