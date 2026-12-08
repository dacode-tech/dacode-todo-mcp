//! Waves in the log (D32): the two event kinds, task membership riding
//! the task's own events, replay equality, and replay → save byte
//! identity over a snapshot.

use std::fs;

use tempfile::TempDir;
use todo_domain::{DomainError, Status, TaskDraft};
use todo_store::{JsonlStore, Store, StoreError, TaskPatch, WavePatch, from_bytes, to_bytes};

use super::fixtures::{
    at, camera_slug, epic_draft, lines, log_path, repo, task_draft, task_id, wave_draft, wave_id,
};

#[test]
fn wave_events_replay_to_the_same_graph_and_snapshot_bytes() {
    let dir = TempDir::new().unwrap();
    let path = log_path(&dir);
    let mut store = JsonlStore::create_log(&path, repo()).unwrap();
    let epic = store
        .add_epic(epic_draft("the epic"), at("2026-09-25T08:05:00Z"))
        .unwrap();
    let wave = store
        .add_wave(wave_draft("parallel lane"), at("2026-09-25T08:06:00Z"))
        .unwrap();
    assert_eq!(wave.id, wave_id(1));

    let mut draft = task_draft(&epic.id, "a member");
    draft.wave = Some(wave.id.clone());
    let task = store.add_task(draft, at("2026-09-25T09:00:00Z")).unwrap();
    assert_eq!(task.wave, Some(wave.id.clone()));

    store
        .update_wave(
            wave.id.clone(),
            at("2026-09-25T09:05:00Z"),
            WavePatch {
                title: Some("parallel lane (v2)".to_owned()),
                description: Some("both lanes".to_owned()),
                status: Some(Status::InWork),
                references: None,
            },
        )
        .unwrap();
    // A clear and a re-set, both through the three-state patch.
    store
        .update_task(
            task.id.clone(),
            at("2026-09-25T09:10:00Z"),
            TaskPatch {
                wave: Some(None),
                ..TaskPatch::default()
            },
        )
        .unwrap();
    store
        .update_task(
            task.id.clone(),
            at("2026-09-25T09:15:00Z"),
            TaskPatch {
                wave: Some(Some(wave.id.clone())),
                ..TaskPatch::default()
            },
        )
        .unwrap();

    let written = store.graph().clone();
    let snapshot_offset = store.snapshot().unwrap();
    let first_snapshot = fs::read(dir.path().join("event-log.jsonl.snapshot")).unwrap();
    assert_eq!(snapshot_offset, fs::read(&path).unwrap().len() as u64);
    drop(store);

    // Both wave kinds and the membership are in the log.
    let log = fs::read(&path).unwrap();
    let text = String::from_utf8_lossy(&log);
    assert!(text.starts_with("{\"format_version\":3}\n"));
    assert!(text.contains("\"kind\":\"wave_add\""));
    assert!(text.contains("\"kind\":\"wave_update\""));
    assert!(text.contains("\"wave\":\"camera:W1\""));

    // Replay restores the same graph, then a second snapshot is
    // byte-identical: replay → save is the identity (§8).
    let reopened = JsonlStore::open_log(&path).unwrap();
    assert_eq!(reopened.graph(), &written);
    assert_eq!(
        reopened.graph().wave(&wave_id(1)).unwrap().title,
        "parallel lane (v2)"
    );
    assert_eq!(
        reopened.graph().task(&task_id(1)).unwrap().wave,
        Some(wave_id(1))
    );
    let mut reopened = reopened;
    reopened.snapshot().unwrap();
    let second_snapshot = fs::read(dir.path().join("event-log.jsonl.snapshot")).unwrap();
    assert_eq!(second_snapshot, first_snapshot);
}

#[test]
fn the_task_wave_patch_is_the_three_state_optional() {
    // Absent keeps, `null` clears, a value replaces — RFC 7386's
    // reading, and the distinction serde's derived `Option<Option<T>>`
    // collapses. A lost clear is a replay that ends elsewhere (D32).
    let untouched = TaskPatch::default();
    assert_eq!(to_bytes(&untouched).unwrap(), b"{}");

    let clearing = TaskPatch {
        wave: Some(None),
        ..TaskPatch::default()
    };
    assert_eq!(to_bytes(&clearing).unwrap(), br#"{"wave":null}"#);
    assert_eq!(
        from_bytes::<TaskPatch>(br#"{"wave":null}"#).unwrap(),
        clearing
    );

    let setting = TaskPatch {
        wave: Some(Some(wave_id(1))),
        ..TaskPatch::default()
    };
    let bytes = to_bytes(&setting).unwrap();
    assert_eq!(bytes, br#"{"wave":"camera:W1"}"#);
    assert_eq!(from_bytes::<TaskPatch>(&bytes).unwrap(), setting);
    assert_eq!(
        to_bytes(&from_bytes::<TaskPatch>(&bytes).unwrap()).unwrap(),
        bytes
    );
}

#[test]
fn a_task_wave_must_name_a_wave_of_the_same_store() {
    let dir = TempDir::new().unwrap();
    let path = log_path(&dir);
    let mut store = JsonlStore::create_log(&path, repo()).unwrap();
    let epic = store
        .add_epic(epic_draft("the epic"), at("2026-09-25T08:05:00Z"))
        .unwrap();
    let before = fs::read(&path).unwrap();

    let mut draft = TaskDraft {
        wave: Some(wave_id(9)),
        ..task_draft(&epic.id, "unknown wave")
    };
    draft.verify = Some("cargo test".to_owned());
    let error = store
        .add_task(draft, at("2026-09-25T09:00:00Z"))
        .unwrap_err();
    assert_eq!(
        error,
        StoreError::Domain(DomainError::UnknownId {
            id: "camera:W9".to_owned()
        })
    );
    assert_eq!(error.code(), "unknown_id");
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(store.graph().tasks().count(), 0);

    let task = store
        .add_task(task_draft(&epic.id, "a task"), at("2026-09-25T09:05:00Z"))
        .unwrap();
    let before = fs::read(&path).unwrap();
    let error = store
        .update_task(
            task.id.clone(),
            at("2026-09-25T09:10:00Z"),
            TaskPatch {
                wave: Some(Some(wave_id(9))),
                ..TaskPatch::default()
            },
        )
        .unwrap_err();
    assert_eq!(error.code(), "unknown_id");
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(store.graph().task(&task.id).unwrap().wave, None);

    // The log's lines are all committed event lines: one per mutation,
    // no extra line for the rejected write.
    assert_eq!(lines(&fs::read(&path).unwrap()).len(), 4);
    assert_eq!(camera_slug().as_str(), "camera");
    drop(store);
}
