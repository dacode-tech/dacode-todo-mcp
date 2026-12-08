//! Handovers (D33): allocation and the five fields, both scope kinds,
//! scope validation, latest-per-scope, the §10 `(scope kind, scope id,
//! handover id)` order, the epic-delete guard, and the replay insert.

use super::*;

fn epic_scope(number: u64) -> HandoverScope {
    HandoverScope::Epic {
        id: epic_id(number),
    }
}

fn wave_scope(number: u64) -> HandoverScope {
    HandoverScope::Wave {
        id: wave_id(number),
    }
}

#[test]
fn handovers_add_allocate_identity_and_stamp_the_caller_time() {
    let mut graph = graph_with_epics(1);
    let draft = handover_draft(epic_scope(1));
    let first = graph.add_handover(draft.clone(), at(1)).unwrap();

    assert_eq!(first.id, handover_id(1));
    assert_eq!(first.repo, slug());
    assert_eq!(first.scope, draft.scope);
    assert_eq!(first.workspace, draft.workspace);
    assert_eq!(first.landed, draft.landed);
    assert_eq!(first.next_step, draft.next_step);
    assert_eq!(first.blocked_on, draft.blocked_on);
    assert_eq!(first.unverified, draft.unverified);
    assert_eq!(first.created, at(1), "the creation instant is the caller's");
    assert_eq!(graph.handover(&first.id), Some(&first));
    assert_eq!(graph.counters().handover(), 1);

    let second = graph.add_handover(draft, at(2)).unwrap();
    assert_eq!(second.id, handover_id(2));
    assert_eq!(second.created, at(2));
    assert_eq!(graph.handovers().count(), 2);
    assert_eq!(graph.counters().handover(), 2);
    assert_invariants(&graph);
}

#[test]
fn handovers_accept_an_epic_or_a_wave_scope() {
    let mut graph = graph_with_epics(1);
    let wave = graph.add_wave(wave_draft("lane")).unwrap();

    let epic = graph
        .add_handover(handover_draft(epic_scope(1)), at(1))
        .unwrap();
    let wave_handover = graph
        .add_handover(
            handover_draft(HandoverScope::Wave {
                id: wave.id.clone(),
            }),
            at(2),
        )
        .unwrap();

    assert_eq!(epic.scope, HandoverScope::Epic { id: epic_id(1) });
    assert_eq!(wave_handover.scope, HandoverScope::Wave { id: wave.id });
    assert_invariants(&graph);
}

#[test]
fn handover_scopes_must_name_a_node_of_this_graph() {
    let mut graph = graph_with_epics(2);
    graph.add_wave(wave_draft("lane")).unwrap();

    let unknown = |id: &str| DomainError::UnknownId { id: id.to_owned() };
    let orphan = |id: &str| DomainError::OrphanNotAllowed { id: id.to_owned() };

    assert_eq!(
        graph.add_handover(handover_draft(epic_scope(9)), at(1)),
        Err(unknown("camera:E9"))
    );
    assert_eq!(
        graph.add_handover(handover_draft(wave_scope(9)), at(2)),
        Err(unknown("camera:W9"))
    );
    // A scope id of another repository is out of scope before it is
    // missing: the slug rule is the outer one.
    assert_eq!(
        graph.add_handover(
            handover_draft(HandoverScope::Epic {
                id: other_epic_id(1),
            }),
            at(3),
        ),
        Err(orphan("dacode:E1"))
    );
    assert_eq!(
        graph.add_handover(
            handover_draft(HandoverScope::Wave {
                id: other_wave_id(1),
            }),
            at(4),
        ),
        Err(orphan("dacode:W1"))
    );

    // A refused add stores nothing and burns no number.
    assert_eq!(graph.handovers().count(), 0);
    assert_eq!(graph.counters().handover(), 0);
}

#[test]
fn latest_handover_is_the_highest_id_per_scope() {
    let mut graph = graph_with_epics(2);
    graph.add_wave(wave_draft("lane")).unwrap();

    let first = graph
        .add_handover(handover_draft(epic_scope(1)), at(1))
        .unwrap();
    let wave = graph
        .add_handover(handover_draft(wave_scope(1)), at(2))
        .unwrap();
    let current = graph
        .add_handover(handover_draft(epic_scope(1)), at(3))
        .unwrap();

    assert_eq!(
        graph.latest_handover(&epic_scope(1)).map(|h| h.id.clone()),
        Some(current.id),
        "the highest H id for the scope is current"
    );
    assert_eq!(
        graph.latest_handover(&wave_scope(1)).map(|h| h.id.clone()),
        Some(wave.id)
    );
    // The earlier recording stays addressable; it is simply not current.
    assert!(graph.handover(&first.id).is_some());
    // A scope with no recording, or one this graph does not hold, is
    // `None` — the accessor is total.
    assert_eq!(graph.latest_handover(&epic_scope(2)), None);
    assert_eq!(graph.latest_handover(&wave_scope(9)), None);
}

#[test]
fn handover_scope_order_is_kind_then_scope_id_then_handover_id() {
    let mut graph = graph_with_epics(2);
    graph.add_wave(wave_draft("one")).unwrap();
    graph.add_wave(wave_draft("two")).unwrap();

    // H1 E1, H2 W1, H3 E1, H4 E2, H5 W2.
    for (scope, step) in [
        (epic_scope(1), 1),
        (wave_scope(1), 2),
        (epic_scope(1), 3),
        (epic_scope(2), 4),
        (wave_scope(2), 5),
    ] {
        graph.add_handover(handover_draft(scope), at(step)).unwrap();
    }

    let mut listed: Vec<(HandoverScope, HandoverId)> = graph
        .handovers()
        .map(|handover| (handover.scope.clone(), handover.id.clone()))
        .collect();
    listed.sort();
    assert_eq!(
        listed,
        vec![
            (epic_scope(1), handover_id(1)),
            (epic_scope(1), handover_id(3)),
            (epic_scope(2), handover_id(4)),
            (wave_scope(1), handover_id(2)),
            (wave_scope(2), handover_id(5)),
        ],
        "§10 orders by scope kind, then scope id, then handover id"
    );
}

#[test]
fn deleting_an_epic_a_handover_scopes_to_is_refused() {
    let mut graph = graph_with_epics(2);
    let wave = graph.add_wave(wave_draft("lane")).unwrap();
    let first = graph
        .add_handover(handover_draft(epic_scope(1)), at(1))
        .unwrap();
    graph
        .add_handover(handover_draft(epic_scope(1)), at(2))
        .unwrap();
    graph
        .add_handover(
            handover_draft(HandoverScope::Wave {
                id: wave.id.clone(),
            }),
            at(3),
        )
        .unwrap();

    // The lowest H id names the offender, deterministically, and nothing
    // is cascaded: the epic, its tasks and every handover stay put.
    assert_eq!(
        graph.delete_epic(epic_id(1)),
        Err(DomainError::OrphanNotAllowed {
            id: first.id.to_string()
        })
    );
    assert!(graph.epic(&epic_id(1)).is_some());
    assert_eq!(graph.handovers().count(), 3);

    // A handover on a wave pins no epic, so E2 is free to go; the wave
    // and its handover outlive it (D32/D33).
    assert_eq!(graph.delete_epic(epic_id(2)), Ok(vec![]));
    assert!(graph.wave(&wave.id).is_some());
    assert_invariants(&graph);
}

#[test]
fn handovers_insert_validates_scope_repo_and_duplicates() {
    let mut graph = graph_with_epics(1);
    graph.add_wave(wave_draft("lane")).unwrap();

    let first = handover_node(1, epic_scope(1));
    graph.insert_handover(first.clone()).unwrap();
    assert_eq!(graph.counters().handover(), 1);
    assert_eq!(graph.handover(&first.id), Some(&first));
    assert_eq!(
        graph.insert_handover(first.clone()),
        Err(DomainError::Duplicate {
            id: "camera:H1".to_owned()
        })
    );

    // An explicit id above the counter raises it; one below leaves it.
    graph
        .insert_handover(handover_node(3, epic_scope(1)))
        .unwrap();
    assert_eq!(graph.counters().handover(), 3);
    graph
        .insert_handover(handover_node(2, wave_scope(1)))
        .unwrap();
    assert_eq!(graph.counters().handover(), 3);

    // The replay path runs the same scope checks as the allocating add.
    assert_eq!(
        graph.insert_handover(handover_node(4, epic_scope(9))),
        Err(DomainError::UnknownId {
            id: "camera:E9".to_owned()
        })
    );
    assert_eq!(
        graph.insert_handover(handover_node(5, wave_scope(9))),
        Err(DomainError::UnknownId {
            id: "camera:W9".to_owned()
        })
    );
    assert_eq!(
        graph.insert_handover(handover_node(
            6,
            HandoverScope::Epic {
                id: other_epic_id(1)
            }
        )),
        Err(DomainError::OrphanNotAllowed {
            id: "dacode:E1".to_owned()
        })
    );

    // A whole node of another repository is orphaned on its own fields,
    // checked before the scope.
    let mut foreign = handover_node(7, epic_scope(1));
    foreign.id = other_handover_id(1);
    foreign.repo = other_slug();
    assert_eq!(
        graph.insert_handover(foreign),
        Err(DomainError::OrphanNotAllowed {
            id: "dacode:H1".to_owned()
        })
    );

    assert_eq!(graph.handovers().count(), 3);
    assert_eq!(graph.counters().handover(), 3);
    assert_invariants(&graph);
}
