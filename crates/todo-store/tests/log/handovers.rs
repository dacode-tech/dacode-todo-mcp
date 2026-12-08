//! Handovers in the log (D33): the `handover_add` event, both scope
//! kinds, scope validation at the store boundary, replay equality and
//! replay → save byte identity over a snapshot.

use std::fs;

use tempfile::TempDir;
use todo_domain::{DomainError, HandoverScope};
use todo_store::{JsonlStore, Store, StoreError};

use super::fixtures::{
    at, camera_slug, epic_draft, handover_draft, lines, log_path, repo, wave_draft,
};

#[test]
fn handover_events_replay_to_the_same_graph_and_snapshot_bytes() {
    let dir = TempDir::new().unwrap();
    let path = log_path(&dir);
    let mut store = JsonlStore::create_log(&path, repo()).unwrap();
    let epic = store
        .add_epic(epic_draft("the epic"), at("2026-09-25T08:05:00Z"))
        .unwrap();
    let wave = store
        .add_wave(wave_draft("parallel lane"), at("2026-09-25T08:06:00Z"))
        .unwrap();

    let epic_handover = store
        .add_handover(
            handover_draft(HandoverScope::Epic {
                id: epic.id.clone(),
            }),
            at("2026-09-25T08:10:00Z"),
        )
        .unwrap();
    assert_eq!(epic_handover.id.to_string(), "camera:H1");
    assert_eq!(epic_handover.created, at("2026-09-25T08:10:00Z"));
    let wave_handover = store
        .add_handover(
            handover_draft(HandoverScope::Wave {
                id: wave.id.clone(),
            }),
            at("2026-09-25T08:20:00Z"),
        )
        .unwrap();
    assert_eq!(wave_handover.id.to_string(), "camera:H2");

    let written = store.graph().clone();
    let snapshot_offset = store.snapshot().unwrap();
    let first_snapshot = fs::read(dir.path().join("event-log.jsonl.snapshot")).unwrap();
    assert_eq!(snapshot_offset, fs::read(&path).unwrap().len() as u64);
    drop(store);

    // The event carries the whole node, and both scope spellings are in
    // the log.
    let log = fs::read(&path).unwrap();
    let text = String::from_utf8_lossy(&log);
    assert_eq!(
        lines(&log)
            .iter()
            .filter(|line| String::from_utf8_lossy(line).contains("\"kind\":\"handover_add\""))
            .count(),
        2
    );
    assert!(text.contains("\"scope\":{\"kind\":\"epic\",\"id\":\"camera:E1\"}"));
    assert!(text.contains("\"scope\":{\"kind\":\"wave\",\"id\":\"camera:W1\"}"));
    assert!(text.contains("\"workspace\""));

    // Replay restores the same graph — the scope references included —
    // and a second snapshot is byte-identical: replay → save is the
    // identity (§8).
    let mut reopened = JsonlStore::open_log(&path).unwrap();
    assert_eq!(reopened.graph(), &written);
    assert_eq!(
        reopened
            .graph()
            .latest_handover(&HandoverScope::Epic { id: epic.id })
            .map(|handover| handover.id.to_string()),
        Some("camera:H1".to_owned())
    );
    assert_eq!(
        reopened
            .graph()
            .latest_handover(&HandoverScope::Wave { id: wave.id })
            .map(|handover| handover.id.to_string()),
        Some("camera:H2".to_owned())
    );
    reopened.snapshot().unwrap();
    let second_snapshot = fs::read(dir.path().join("event-log.jsonl.snapshot")).unwrap();
    assert_eq!(second_snapshot, first_snapshot);
    assert_eq!(camera_slug().as_str(), "camera");
}

#[test]
fn a_handover_scope_must_name_a_node_of_the_same_store() {
    let dir = TempDir::new().unwrap();
    let path = log_path(&dir);
    let mut store = JsonlStore::create_log(&path, repo()).unwrap();
    let epic = store
        .add_epic(epic_draft("the epic"), at("2026-09-25T08:05:00Z"))
        .unwrap();
    store
        .add_wave(wave_draft("parallel lane"), at("2026-09-25T08:06:00Z"))
        .unwrap();
    let before = fs::read(&path).unwrap();

    let unknown = store
        .add_handover(
            handover_draft(HandoverScope::Epic {
                id: "camera:E9".parse().unwrap(),
            }),
            at("2026-09-25T08:10:00Z"),
        )
        .unwrap_err();
    assert_eq!(
        unknown,
        StoreError::Domain(DomainError::UnknownId {
            id: "camera:E9".to_owned()
        })
    );
    assert_eq!(unknown.code(), "unknown_id");

    let foreign = store
        .add_handover(
            handover_draft(HandoverScope::Wave {
                id: "dacode:W1".parse().unwrap(),
            }),
            at("2026-09-25T08:15:00Z"),
        )
        .unwrap_err();
    assert_eq!(
        foreign,
        StoreError::Domain(DomainError::OrphanNotAllowed {
            id: "dacode:W1".to_owned()
        })
    );
    assert_eq!(foreign.code(), "orphan_not_allowed");

    // Both refusals were atomic: no node, no burned number, no line.
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(store.graph().handovers().count(), 0);
    assert_eq!(store.graph().counters().handover(), 0);
    assert_eq!(lines(&fs::read(&path).unwrap()).len(), 4);

    // A validated scope cannot be left dangling: the epic-delete guard
    // names the handover and writes nothing.
    let handover = store
        .add_handover(
            handover_draft(HandoverScope::Epic {
                id: epic.id.clone(),
            }),
            at("2026-09-25T08:20:00Z"),
        )
        .unwrap();
    let before = fs::read(&path).unwrap();
    let error = store
        .delete_epic(epic.id.clone(), at("2026-09-25T08:25:00Z"))
        .unwrap_err();
    assert_eq!(
        error,
        StoreError::Domain(DomainError::OrphanNotAllowed {
            id: handover.id.to_string()
        })
    );
    assert_eq!(error.code(), "orphan_not_allowed");
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(store.graph().epic(&epic.id).is_some());
    drop(store);
}
