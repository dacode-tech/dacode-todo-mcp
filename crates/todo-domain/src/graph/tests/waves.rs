//! Waves (D32): CRUD, task membership, the query filters and their
//! ordering neutrality, the wave-scoped summary's arithmetic, and a
//! seeded property run over membership and filters.
//!
//! The naive recomputations read only the public accessors and spell
//! the membership predicate and the filters out by hand, so agreement
//! with production cannot come from a shared bug — the same discipline
//! the sibling suites use.

use std::collections::BTreeSet;

use crate::{DecisionCounts, NextItem, StatusCounts, TaskFilter};

use super::seeded::Rng;
use super::*;

// ---------------------------------------------------------------------
// Wave CRUD (the epic pattern, no timestamps, no delete).
// ---------------------------------------------------------------------

#[test]
fn waves_add_allocate_update_and_report() {
    let mut graph = empty_graph();
    let first = graph.add_wave(wave_draft("parallel lane")).unwrap();
    assert_eq!(first.id, wave_id(1));
    assert_eq!(first.repo, slug());
    assert_eq!(first.status, Status::Open);

    let updated = graph
        .update_wave(first.id.clone(), |wave| {
            wave.title = "parallel lane (v2)".to_owned();
            wave.description = "the v2 SoC runs both lanes".to_owned();
            wave.status = Status::InWork;
        })
        .unwrap();
    assert_eq!(updated.title, "parallel lane (v2)");
    assert_eq!(updated.status, Status::InWork);
    assert_eq!(graph.wave(&first.id), Some(&updated));

    // Identity is not patchable.
    let patched = graph
        .update_wave(first.id.clone(), |wave| {
            wave.id = wave_id(9);
            wave.repo = other_slug();
        })
        .unwrap();
    assert_eq!(patched.id, wave_id(1));
    assert_eq!(patched.repo, slug());

    let second = graph.add_wave(wave_draft("second lane")).unwrap();
    assert_eq!(second.id, wave_id(2));
    assert_eq!(graph.waves().count(), 2);
    assert_eq!(graph.counters().wave(), 2);

    assert_eq!(
        graph.update_wave(wave_id(9), |_| {}),
        Err(DomainError::UnknownId {
            id: "camera:W9".to_owned()
        })
    );
}

#[test]
fn waves_insert_validates_scope_and_duplicates() {
    let mut graph = empty_graph();
    graph.insert_wave(wave_node(1)).unwrap();
    assert_eq!(graph.counters().wave(), 1);
    assert_eq!(
        graph.insert_wave(wave_node(1)),
        Err(DomainError::Duplicate {
            id: "camera:W1".to_owned()
        })
    );

    // A wave of another repository has no repo here: orphan_not_allowed,
    // the scope rule every kind shares.
    let mut foreign = wave_node(2);
    foreign.id = other_wave_id(1);
    foreign.repo = other_slug();
    assert_eq!(
        graph.insert_wave(foreign),
        Err(DomainError::OrphanNotAllowed {
            id: "dacode:W1".to_owned()
        })
    );

    // An explicit-id insert below the counter does not lower it.
    graph.insert_wave(wave_node(3)).unwrap();
    assert_eq!(graph.counters().wave(), 3);
}

// ---------------------------------------------------------------------
// Task membership.
// ---------------------------------------------------------------------

#[test]
fn task_wave_membership_is_validated_and_durable() {
    let mut graph = graph_with_epics(1);
    let wave = graph.add_wave(wave_draft("lane")).unwrap();

    let mut draft = task_draft(&epic_id(1));
    draft.wave = Some(wave.id.clone());
    let task = graph.add_task(draft.clone(), at(0)).unwrap();
    assert_eq!(task.wave, Some(wave.id.clone()));
    assert_eq!(
        graph
            .tasks_of_wave(&wave.id)
            .iter()
            .map(|task| task.id.clone())
            .collect::<Vec<_>>(),
        vec![task.id.clone()]
    );

    // An unknown wave is rejected atomically: nothing stored, no number
    // burned.
    let mut unknown = task_draft(&epic_id(1));
    unknown.wave = Some(wave_id(9));
    assert_eq!(
        graph.add_task(unknown, at(0)),
        Err(DomainError::UnknownId {
            id: "camera:W9".to_owned()
        })
    );
    assert_eq!(graph.tasks().count(), 1);
    assert_eq!(graph.counters().task(), 1);

    // A wave id from another repo cannot enter this graph either.
    let mut foreign = task_draft(&epic_id(1));
    foreign.wave = Some(other_wave_id(1));
    assert_eq!(
        graph.add_task(foreign, at(0)),
        Err(DomainError::UnknownId {
            id: "dacode:W1".to_owned()
        })
    );

    // An update setting an unknown wave is rejected; the stored task
    // keeps its membership.
    assert_eq!(
        graph.update_task(task.id.clone(), at(1), |task| {
            task.wave = Some(wave_id(9));
        }),
        Err(DomainError::UnknownId {
            id: "camera:W9".to_owned()
        })
    );
    assert_eq!(graph.task(&task.id).unwrap().wave, Some(wave.id.clone()));

    // Clearing is allowed, and the membership is durable through a
    // terminal status while it is set.
    let second = graph.add_wave(wave_draft("second")).unwrap();
    let cleared = graph
        .update_task(task.id.clone(), at(2), |task| task.wave = None)
        .unwrap();
    assert_eq!(cleared.wave, None);
    let moved = graph
        .update_task(task.id.clone(), at(3), |task| {
            task.wave = Some(second.id.clone());
        })
        .unwrap();
    assert_eq!(moved.wave, Some(second.id.clone()));
    let closed = graph
        .update_task(task.id.clone(), at(4), |task| {
            task.status = Status::Closed;
            task.evidence = Some("ran it".to_owned());
        })
        .unwrap();
    assert_eq!(closed.status, Status::Closed);
    assert_eq!(closed.wave, Some(second.id.clone()));
    assert_eq!(graph.tasks_of_wave(&second.id).len(), 1);

    // A wave the graph does not hold is an empty membership read, not a
    // panic — the accessor is total.
    assert!(graph.tasks_of_wave(&wave_id(9)).is_empty());

    // No cascade: deleting the task's epic takes the task (it is
    // terminal) and leaves the wave as a grouping with no members.
    let cascade = graph.delete_epic(epic_id(1)).unwrap();
    assert_eq!(cascade, vec![task.id.clone()]);
    assert!(graph.wave(&second.id).is_some());
    assert!(graph.tasks_of_wave(&second.id).is_empty());
}

// ---------------------------------------------------------------------
// The filters: membership, AND, and no reordering.
// ---------------------------------------------------------------------

/// E1: U1(W1), U2(W1), U3(W2); E2: U4(W1), U5(None), U6(W1, closed).
fn wave_world() -> (Graph, WaveId, WaveId) {
    let mut graph = graph_with_epics(2);
    let w1 = graph.add_wave(wave_draft("lane one")).unwrap();
    let w2 = graph.add_wave(wave_draft("lane two")).unwrap();
    let mut add = |epic: u64, wave: Option<WaveId>, status: Status| {
        let mut draft = task_draft(&epic_id(epic));
        draft.wave = wave;
        draft.status = status;
        if status == Status::Closed {
            draft.evidence = Some("42 passed".to_owned());
        }
        graph.add_task(draft, at(0)).unwrap()
    };
    add(1, Some(w1.id.clone()), Status::Open); // U1
    add(1, Some(w1.id.clone()), Status::Open); // U2
    add(1, Some(w2.id.clone()), Status::Open); // U3
    add(2, Some(w1.id.clone()), Status::Open); // U4
    add(2, None, Status::Open); // U5
    add(2, Some(w1.id.clone()), Status::Closed); // U6
    // U1 → U4: a cross-epic dependency the filters must honor.
    graph.link_blocks(task_edge(1, 4)).unwrap();
    (graph, w1.id, w2.id)
}

fn ids(items: &[NextItem]) -> Vec<TaskId> {
    items.iter().map(|item| item.task.clone()).collect()
}

fn listed(graph: &Graph, filter: &TaskFilter) -> Vec<TaskId> {
    graph
        .task_list(filter)
        .unwrap()
        .into_iter()
        .map(|row| row.task)
        .collect()
}

#[test]
fn wave_filters_narrow_the_same_population_and_never_reorder() {
    let (graph, w1, w2) = wave_world();
    let repo_order = graph.canonical_order();

    let expected_w1: Vec<TaskId> = repo_order
        .iter()
        .filter(|id| graph.task(id).unwrap().wave.as_ref() == Some(&w1))
        .cloned()
        .collect();
    assert_eq!(
        expected_w1,
        vec![task_id(1), task_id(2), task_id(4), task_id(6)],
        "the premise: the repo order filtered, never re-sorted"
    );

    // task_list: the wave filter is a subsequence of the canonical
    // order; epic + wave AND.
    assert_eq!(
        listed(
            &graph,
            &TaskFilter {
                wave: Some(w1.clone()),
                ..Default::default()
            }
        ),
        expected_w1
    );
    assert_eq!(
        listed(
            &graph,
            &TaskFilter {
                epic: Some(epic_id(2)),
                wave: Some(w1.clone()),
                ..Default::default()
            }
        ),
        vec![task_id(4), task_id(6)]
    );

    // next_task / next_items: the same narrowed list, actionable only.
    assert_eq!(graph.next_task(Some(&w1)).unwrap().task, Some(task_id(1)));
    assert_eq!(
        ids(&graph.next_items(Some(&w1), u64::MAX).unwrap().items),
        vec![task_id(1), task_id(2)],
        "U4 is held by U1 and U6 is closed: neither is actionable"
    );
    assert_eq!(
        ids(&graph.next_items(Some(&w1), 2).unwrap().items),
        vec![task_id(1), task_id(2)]
    );
    assert_eq!(
        graph
            .next_task_of_epic(&epic_id(2), Some(&w1))
            .unwrap()
            .task,
        None,
        "U4 is held by the cross-epic U1; U6 is closed"
    );
    assert_eq!(
        ids(&graph
            .next_items_of_epic(&epic_id(1), Some(&w1), u64::MAX)
            .unwrap()
            .items),
        vec![task_id(1), task_id(2)]
    );

    // The other wave has its own membership.
    assert_eq!(
        listed(
            &graph,
            &TaskFilter {
                wave: Some(w2.clone()),
                ..Default::default()
            }
        ),
        vec![task_id(3)]
    );

    // Unknown waves are named errors on every surface; the repo scope is
    // unchanged.
    let unknown = wave_id(9);
    assert_eq!(
        graph.next_task(Some(&unknown)).unwrap_err().code().as_str(),
        "unknown_id"
    );
    assert_eq!(
        graph
            .next_items(Some(&unknown), 1)
            .unwrap_err()
            .code()
            .as_str(),
        "unknown_id"
    );
    assert_eq!(
        graph
            .next_task_of_epic(&epic_id(1), Some(&unknown))
            .unwrap_err()
            .code()
            .as_str(),
        "unknown_id"
    );
    assert_eq!(
        graph
            .next_items_of_epic(&epic_id(1), Some(&unknown), 1)
            .unwrap_err()
            .code()
            .as_str(),
        "unknown_id"
    );
    assert_eq!(
        graph
            .task_list(&TaskFilter {
                wave: Some(unknown.clone()),
                ..Default::default()
            })
            .unwrap_err()
            .code()
            .as_str(),
        "unknown_id"
    );
    assert_eq!(
        graph
            .status_summary(Some(&unknown))
            .unwrap_err()
            .code()
            .as_str(),
        "unknown_id"
    );
    assert_eq!(
        graph
            .status_summary_of_epic(&epic_id(1), Some(&unknown))
            .unwrap_err()
            .code()
            .as_str(),
        "unknown_id"
    );

    // A wave filter that matches no task is an empty answer, not an
    // error: W2 has no member in E2.
    assert!(
        listed(
            &graph,
            &TaskFilter {
                epic: Some(epic_id(2)),
                wave: Some(w2.clone()),
                ..Default::default()
            }
        )
        .is_empty()
    );
    assert_eq!(graph.next_task(Some(&w2)).unwrap().task, Some(task_id(3)));
}

#[test]
fn wave_membership_moves_only_by_explicit_update() {
    let (mut graph, w1, w2) = wave_world();
    // U2 leaves W1 for W2; U1's terminal status does not clear it.
    graph
        .update_task(task_id(2), at(1), |task| task.wave = Some(w2.clone()))
        .unwrap();
    graph
        .update_task(task_id(1), at(2), |task| {
            task.status = Status::Closed;
            task.evidence = Some("ran it".to_owned());
        })
        .unwrap();
    assert_eq!(
        listed(
            &graph,
            &TaskFilter {
                wave: Some(w1.clone()),
                ..Default::default()
            }
        ),
        vec![task_id(1), task_id(4), task_id(6)]
    );
    assert_eq!(
        listed(
            &graph,
            &TaskFilter {
                wave: Some(w2),
                ..Default::default()
            }
        ),
        vec![task_id(2), task_id(3)]
    );
    // A cleared membership leaves both lanes.
    graph
        .update_task(task_id(4), at(3), |task| task.wave = None)
        .unwrap();
    assert_eq!(
        listed(
            &graph,
            &TaskFilter {
                wave: Some(w1),
                ..Default::default()
            }
        ),
        vec![task_id(1), task_id(6)]
    );
}

#[test]
fn task_list_rows_carry_the_wave_membership() {
    // The row payload is the signed text (§6, D32): the task, its
    // blockers, its priority and its wave — read off the node after
    // the filter chose the row.
    let (graph, w1, _) = wave_world();
    let rows = graph
        .task_list(&TaskFilter {
            wave: Some(w1.clone()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        rows.iter().map(|row| row.task.clone()).collect::<Vec<_>>(),
        vec![task_id(1), task_id(2), task_id(4), task_id(6)]
    );
    assert!(rows.iter().all(|row| row.wave.as_ref() == Some(&w1)));
    let all = graph.task_list(&TaskFilter::default()).unwrap();
    assert_eq!(
        all.iter()
            .find(|row| row.task == task_id(5))
            .and_then(|row| row.wave.clone()),
        None,
        "a task outside every wave carries null"
    );
}

// ---------------------------------------------------------------------
// The wave-scoped summary (§6's D16 arithmetic, D32).
// ---------------------------------------------------------------------

fn counts_total(counts: &StatusCounts) -> u64 {
    counts.open + counts.in_work + counts.blocked + counts.deferred + counts.closed + counts.wontfix
}

#[test]
fn wave_summary_counts_members_their_epics_and_their_gates() {
    let (mut graph, w1, w2) = wave_world();
    // Two decisions: D1 gates U2 (a member task), D2 gates E1 (a member
    // epic). A doc exists in the repo but belongs to no wave.
    graph
        .add_decision(decision_draft("gate a task"), at(0))
        .unwrap();
    graph
        .add_decision(decision_draft("gate an epic"), at(0))
        .unwrap();
    graph.add_doc(doc_draft("notes"), at(0)).unwrap();
    graph.link_blocks(gate_task(1, 2)).unwrap();
    graph.link_blocks(gate_epic(2, 1)).unwrap();

    let summary = graph.status_summary(Some(&w1)).unwrap();
    // Members: U1 open, U2 open, U4 open, U6 closed.
    assert_eq!(counts_total(&summary.tasks), 4);
    assert_eq!((summary.tasks.open, summary.tasks.closed), (3, 1));
    // Epics the members belong to: E1 and E2, once each.
    assert_eq!(counts_total(&summary.epics), 2);
    // Decisions gating the members or their epics: D1 and D2.
    assert_eq!(counts_total_decision(&summary.decisions), 2);
    // A wave owns no docs; waves themselves are not counted.
    assert_eq!(summary.docs, 0);
    assert_eq!(summary.open.tasks, 3);
    assert_eq!(summary.deferred.total, 0);

    // Epic + wave: the explicit epic is counted once, and the decisions
    // gating it or its members count.
    let epic = graph
        .status_summary_of_epic(&epic_id(1), Some(&w1))
        .unwrap();
    assert_eq!(counts_total(&epic.tasks), 2);
    assert_eq!(counts_total(&epic.epics), 1);
    assert_eq!(counts_total_decision(&epic.decisions), 2);
    assert_eq!(epic.docs, 0);

    // W2's only member is U3 under E1: E1's epic gate D2 counts, the
    // task gate D1 does not (U2 is not a W2 member).
    let w2_summary = graph.status_summary(Some(&w2)).unwrap();
    assert_eq!(counts_total(&w2_summary.tasks), 1);
    assert_eq!(counts_total(&w2_summary.epics), 1);
    assert_eq!(counts_total_decision(&w2_summary.decisions), 1);

    // The wave scope's gate set (D32) is the same rule the summary
    // counts: the member epics' and member tasks' decisions, ascending.
    assert_eq!(
        graph.gating_decisions_of_wave(&w1, None).unwrap(),
        vec![decision_id(1), decision_id(2)]
    );
    assert_eq!(
        graph
            .gating_decisions_of_wave(&w1, Some(&epic_id(1)))
            .unwrap(),
        vec![decision_id(1), decision_id(2)],
        "the explicit epic's own gates join the member tasks'"
    );
    assert_eq!(
        graph.gating_decisions_of_wave(&w2, None).unwrap(),
        vec![decision_id(2)],
        "D1 gates a task outside W2, so only the epic gate counts"
    );
    assert_eq!(
        graph
            .gating_decisions_of_wave(&wave_id(9), None)
            .unwrap_err()
            .code()
            .as_str(),
        "unknown_id"
    );
    assert_eq!(
        graph
            .gating_decisions_of_wave(&w1, Some(&epic_id(9)))
            .unwrap_err()
            .code()
            .as_str(),
        "unknown_id"
    );

    // The repo scope is unchanged: every epic, task, decision and doc.
    let repo = graph.status_summary(None).unwrap();
    assert_eq!(repo.docs, 1);
    assert_eq!(counts_total(&repo.tasks), 6);
    assert_eq!(counts_total(&repo.epics), 2);
    assert_eq!(counts_total_decision(&repo.decisions), 2);
}

fn counts_total_decision(counts: &DecisionCounts) -> u64 {
    counts.open + counts.signed + counts.superseded
}

// ---------------------------------------------------------------------
// The seeded property run.
// ---------------------------------------------------------------------

const SEEDS: [u64; 4] = [11, 29, 0x5A5E, 0x5EED_5EED];
const STEPS: u64 = 240;

#[test]
fn waves_seeded_membership_and_filters_agree() {
    for seed in SEEDS {
        let graph = run_wave_sequence(seed, STEPS);
        assert!(graph.waves().count() > 0, "seed {seed} built no waves");
        assert!(
            graph.tasks().any(|task| task.wave.is_some()),
            "seed {seed} built no members"
        );

        for wave in graph.waves() {
            let naive: Vec<TaskId> = graph
                .tasks()
                .filter(|task| task.wave.as_ref() == Some(&wave.id))
                .map(|task| task.id.clone())
                .collect();
            assert_eq!(
                graph
                    .tasks_of_wave(&wave.id)
                    .iter()
                    .map(|task| task.id.clone())
                    .collect::<Vec<_>>(),
                naive,
                "seed {seed}: tasks_of_wave disagrees for {}",
                wave.id
            );

            let filter = TaskFilter {
                wave: Some(wave.id.clone()),
                ..Default::default()
            };
            let expected: Vec<TaskId> = graph
                .canonical_order()
                .into_iter()
                .filter(|id| {
                    graph
                        .task(id)
                        .is_some_and(|task| task.wave.as_ref() == Some(&wave.id))
                })
                .collect();
            assert_eq!(listed(&graph, &filter), expected, "seed {seed}: listing");

            let expected_next = expected.iter().find(|id| graph.is_actionable(id)).cloned();
            assert_eq!(
                graph.next_task(Some(&wave.id)).unwrap().task,
                expected_next,
                "seed {seed}: next_task"
            );
            let batch = graph.next_items(Some(&wave.id), u64::MAX).unwrap();
            let expected_items: Vec<TaskId> = expected
                .iter()
                .filter(|id| graph.is_actionable(id))
                .cloned()
                .collect();
            assert_eq!(ids(&batch.items), expected_items, "seed {seed}: batch");

            let summary = graph.status_summary(Some(&wave.id)).unwrap();
            assert_eq!(
                counts_total(&summary.tasks),
                naive.len() as u64,
                "seed {seed}: summary task total"
            );
            assert_eq!(
                summary.deferred,
                graph.next_task(Some(&wave.id)).unwrap().deferred,
                "seed {seed}: summary and selection disagree"
            );
            let members: BTreeSet<_> = graph
                .tasks_of_wave(&wave.id)
                .iter()
                .map(|task| task.epic.clone())
                .collect();
            assert_eq!(
                counts_total(&summary.epics),
                members.len() as u64,
                "seed {seed}: summary epic total"
            );
            assert_eq!(summary.docs, 0);
        }

        // Same seed, same state and same answers.
        let again = run_wave_sequence(seed, STEPS);
        assert_eq!(graph, again, "seed {seed} diverged");
        assert_eq!(fingerprint(&graph), fingerprint(&again));
    }
}

/// One pseudo-random wave/membership sequence. Every mutation goes
/// through the public API, and the invariant scan runs after each step.
fn run_wave_sequence(seed: u64, steps: u64) -> Graph {
    let mut rng = Rng(seed);
    let mut graph = graph_with_epics(2);
    let mut step = 0;
    while step < steps {
        match rng.below(5) {
            0 => {
                let wave = graph.add_wave(wave_draft(&format!("wave {step}"))).unwrap();
                debug_assert_eq!(wave.id.number(), graph.counters().wave());
            }
            1 => {
                let wave = graph.waves().last().map(|wave| wave.id.clone());
                let mut draft = task_draft(&epic_id(1 + (step % 2)));
                draft.wave = if rng.below(3) == 0 { None } else { wave };
                if rng.below(8) == 0 {
                    draft.verify = None;
                }
                draft.status = match rng.below(6) {
                    0 => Status::InWork,
                    1 => Status::Blocked,
                    2 => Status::Deferred,
                    3 => Status::Closed,
                    _ => Status::Open,
                };
                if draft.status == Status::Closed {
                    draft.evidence = Some("ran it".to_owned());
                }
                if draft.status.requires_note() {
                    draft.note = Some("held".to_owned());
                }
                let _ = graph.add_task(draft, at(step));
            }
            2 => {
                let task = graph.tasks().last().map(|task| task.id.clone());
                if let Some(task) = task {
                    let wave = graph.waves().last().map(|wave| wave.id.clone());
                    let choice = rng.below(4);
                    let _ = graph.update_task(task, at(step), |task| {
                        task.wave = match choice {
                            0 => None,
                            1 => wave,
                            2 => Some(wave_id(99)),
                            _ => task.wave.clone(),
                        };
                    });
                }
            }
            3 => {
                let wave = graph.waves().last().map(|wave| wave.id.clone());
                if let Some(wave) = wave {
                    let status = match rng.below(3) {
                        0 => Status::InWork,
                        1 => Status::Closed,
                        _ => Status::Open,
                    };
                    let _ = graph.update_wave(wave, |wave| wave.status = status);
                }
            }
            _ => {
                let first = graph.tasks().last().map(|task| task.id.clone());
                let second = graph.tasks().next().map(|task| task.id.clone());
                if let (Some(from), Some(to)) = (first, second)
                    && from != to
                {
                    let _ = graph.link_blocks(BlocksEdge::TaskToTask { from, to });
                }
            }
        }
        assert_invariants(&graph);
        step += 1;
    }
    graph
}
