//! D31's store-side reopen sweep (spec §5.2): the write that finishes a
//! predecessor reopens the `blocked` tasks it releases, one event each,
//! after the primary line. External holds and `deferred` stay put.

use tempfile::TempDir;
use todo_domain::{
    BlocksEdge, Confidence, DecisionDraft, DecisionStatus, References, Size, Status, TaskDraft,
};
use todo_store::{DataRoot, DecisionPatch, JsonlStore, Store, TaskPatch};

use super::fixtures::{at, camera_slug, epic_draft, repo, rewards_config, task_draft, task_id};

/// A blocked draft with the note the closure discipline requires.
fn blocked_draft(epic: &todo_domain::EpicId, title: &str) -> TaskDraft {
    TaskDraft {
        wave: None,
        status: Status::Blocked,
        note: Some("waiting on the blocker".to_owned()),
        ..task_draft(epic, title)
    }
}

/// The closure patch the sweep's trigger reads.
fn closed_patch() -> TaskPatch {
    TaskPatch {
        wave: None,
        status: Some(Status::Closed),
        evidence: Some(Some("done".to_owned())),
        ..TaskPatch::default()
    }
}

#[test]
fn closing_the_last_task_predecessor_reopens_the_blocked_dependent() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("event-log.jsonl");
    let mut store = JsonlStore::create_log(&path, repo()).unwrap();
    let epic = store
        .add_epic(epic_draft("E"), at("2026-09-25T08:59:00Z"))
        .unwrap();
    let blocker = store
        .add_task(task_draft(&epic.id, "blocker"), at("2026-09-25T09:00:00Z"))
        .unwrap();
    let dependent = store
        .add_task(
            blocked_draft(&epic.id, "dependent"),
            at("2026-09-25T09:01:00Z"),
        )
        .unwrap();
    store
        .link_blocks(
            BlocksEdge::TaskToTask {
                from: blocker.id.clone(),
                to: dependent.id.clone(),
            },
            at("2026-09-25T09:02:00Z"),
        )
        .unwrap();
    assert_eq!(
        store.graph().task(&dependent.id).unwrap().status,
        Status::Blocked
    );

    store
        .close_task(
            blocker.id.clone(),
            at("2026-09-25T09:03:00Z"),
            closed_patch(),
            None,
        )
        .unwrap();

    let reopened = store.graph().task(&dependent.id).unwrap();
    assert_eq!(reopened.status, Status::Open);
    assert_eq!(reopened.note, None);
    // One extra event, after the close, canonical spelling.
    let log = std::fs::read_to_string(&path).unwrap();
    let last = log.lines().last().unwrap();
    assert!(last.contains(r#""kind":"task_update""#), "{last}");
    assert!(last.contains(r#""id":"camera:U2""#), "{last}");
    assert!(
        last.contains(r#""ts":"2026-09-25T09:03:00.000000000Z""#),
        "the reopen carries the finishing write's instant: {last}"
    );
    assert!(
        last.contains(r#""patch":{"status":"open","note":null}"#),
        "{last}"
    );
}

#[test]
fn an_external_hold_and_a_deferred_dependent_stay_put() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("event-log.jsonl");
    let mut store = JsonlStore::create_log(&path, repo()).unwrap();
    let epic = store
        .add_epic(epic_draft("E"), at("2026-09-25T08:59:00Z"))
        .unwrap();
    let external = store
        .add_task(
            blocked_draft(&epic.id, "external hold"),
            at("2026-09-25T09:00:00Z"),
        )
        .unwrap();
    let deferred = store
        .add_task(
            TaskDraft {
                wave: None,
                status: Status::Deferred,
                note: Some("later".to_owned()),
                ..task_draft(&epic.id, "deferred")
            },
            at("2026-09-25T09:01:00Z"),
        )
        .unwrap();
    let blocker = store
        .add_task(task_draft(&epic.id, "blocker"), at("2026-09-25T09:02:00Z"))
        .unwrap();
    let dependent = store
        .add_task(
            blocked_draft(&epic.id, "dependent"),
            at("2026-09-25T09:03:00Z"),
        )
        .unwrap();
    store
        .link_blocks(
            BlocksEdge::TaskToTask {
                from: blocker.id.clone(),
                to: dependent.id.clone(),
            },
            at("2026-09-25T09:04:00Z"),
        )
        .unwrap();
    // The deferred task's until-target finishes too; D9 still keeps it.
    store
        .link_blocks(
            BlocksEdge::TaskToTask {
                from: blocker.id.clone(),
                to: deferred.id.clone(),
            },
            at("2026-09-25T09:05:00Z"),
        )
        .unwrap();

    store
        .close_task(blocker.id, at("2026-09-25T09:06:00Z"), closed_patch(), None)
        .unwrap();

    assert_eq!(
        store.graph().task(&external.id).unwrap().status,
        Status::Blocked,
        "no predecessor to resolve"
    );
    assert_eq!(
        store.graph().task(&deferred.id).unwrap().status,
        Status::Deferred,
        "deferred never reopens by an edge completing"
    );
    assert_eq!(
        store.graph().task(&dependent.id).unwrap().status,
        Status::Open
    );
}

#[test]
fn signing_the_last_decision_gate_reopens_the_blocked_dependent() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("event-log.jsonl");
    let mut store = JsonlStore::create_log(&path, repo()).unwrap();
    let epic = store
        .add_epic(epic_draft("E"), at("2026-09-25T08:59:00Z"))
        .unwrap();
    let decision = store
        .add_decision(
            DecisionDraft {
                title: "Gate the epic".to_owned(),
                status: DecisionStatus::Open,
                options: vec!["(a) this".to_owned(), "(b) that".to_owned()],
                recommendation: Some("(a)".to_owned()),
                resolution: None,
                confidence: Confidence::Medium,
                references: References::new(),
            },
            at("2026-09-25T09:00:00Z"),
        )
        .unwrap();
    store
        .link_blocks(
            BlocksEdge::DecisionToEpic {
                from: decision.id.clone(),
                to: epic.id.clone(),
            },
            at("2026-09-25T09:01:00Z"),
        )
        .unwrap();
    let dependent = store
        .add_task(
            blocked_draft(&epic.id, "dependent"),
            at("2026-09-25T09:02:00Z"),
        )
        .unwrap();

    store
        .update_decision(
            decision.id,
            at("2026-09-25T09:03:00Z"),
            DecisionPatch {
                status: Some(DecisionStatus::Signed),
                resolution: Some(Some("signed by the user".to_owned())),
                ..DecisionPatch::default()
            },
        )
        .unwrap();

    let reopened = store.graph().task(&dependent.id).unwrap();
    assert_eq!(reopened.status, Status::Open);
    assert_eq!(reopened.note, None);
    let log = std::fs::read_to_string(&path).unwrap();
    let last = log.lines().last().unwrap();
    assert!(last.contains(r#""id":"camera:U1""#), "{last}");
    assert!(
        last.contains(r#""patch":{"status":"open","note":null}"#),
        "{last}"
    );
}

#[test]
fn one_close_releases_every_dependent_in_task_id_order() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("event-log.jsonl");
    let mut store = JsonlStore::create_log(&path, repo()).unwrap();
    let epic = store
        .add_epic(epic_draft("E"), at("2026-09-25T09:00:00Z"))
        .unwrap();
    let blocker = store
        .add_task(task_draft(&epic.id, "blocker"), at("2026-09-25T09:01:00Z"))
        .unwrap();
    let first = store
        .add_task(blocked_draft(&epic.id, "first"), at("2026-09-25T09:02:00Z"))
        .unwrap();
    let second = store
        .add_task(
            blocked_draft(&epic.id, "second"),
            at("2026-09-25T09:03:00Z"),
        )
        .unwrap();
    for to in [first.id.clone(), second.id.clone()] {
        store
            .link_blocks(
                BlocksEdge::TaskToTask {
                    from: blocker.id.clone(),
                    to,
                },
                at("2026-09-25T09:04:00Z"),
            )
            .unwrap();
    }

    store
        .close_task(blocker.id, at("2026-09-25T09:05:00Z"), closed_patch(), None)
        .unwrap();

    let log = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    let tail = &lines[lines.len() - 2..];
    assert!(tail[0].contains(r#""id":"camera:U2""#), "{}", tail[0]);
    assert!(tail[0].contains(r#""status":"open""#), "{}", tail[0]);
    assert!(tail[1].contains(r#""id":"camera:U3""#), "{}", tail[1]);
    assert!(tail[1].contains(r#""status":"open""#), "{}", tail[1]);

    // Replay of the same bytes rebuilds the same released state.
    drop(store);
    let reopened = JsonlStore::open_log(&path).unwrap();
    for id in [2, 3] {
        let task = reopened.graph().task(&task_id(id)).unwrap();
        assert_eq!(task.status, Status::Open, "U{id} replays open");
    }
    assert_eq!(
        reopened.graph().task(&task_id(1)).unwrap().status,
        Status::Closed
    );
}

#[test]
fn the_reward_line_precedes_the_reopen_lines() {
    let dir = TempDir::new().unwrap();
    let root = DataRoot::new(dir.path());
    root.save_config(&rewards_config()).unwrap();
    let mut store = root.register(repo()).unwrap();
    let epic = store
        .add_epic(epic_draft("E"), at("2026-09-25T09:00:00Z"))
        .unwrap();
    let blocker = store
        .add_task(task_draft(&epic.id, "blocker"), at("2026-09-25T09:01:00Z"))
        .unwrap();
    let dependent = store
        .add_task(
            blocked_draft(&epic.id, "dependent"),
            at("2026-09-25T09:02:00Z"),
        )
        .unwrap();
    store
        .link_blocks(
            BlocksEdge::TaskToTask {
                from: blocker.id.clone(),
                to: dependent.id.clone(),
            },
            at("2026-09-25T09:03:00Z"),
        )
        .unwrap();

    store
        .close_task(
            blocker.id,
            at("2026-09-25T09:04:00Z"),
            closed_patch(),
            Some(Size::M),
        )
        .unwrap();

    let log = std::fs::read_to_string(root.log_path(&camera_slug())).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    let tail = &lines[lines.len() - 3..];
    assert!(tail[0].contains(r#""kind":"task_update""#), "{}", tail[0]);
    assert!(tail[0].contains(r#""id":"camera:U1""#), "{}", tail[0]);
    assert!(tail[1].contains(r#""kind":"reward_grant""#), "{}", tail[1]);
    assert!(tail[2].contains(r#""id":"camera:U2""#), "{}", tail[2]);
    assert!(tail[2].contains(r#""status":"open""#), "{}", tail[2]);
}

#[test]
fn the_sweep_follows_the_finished_endpoint_and_a_retry_heals() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("event-log.jsonl");
    let mut store = JsonlStore::create_log(&path, repo()).unwrap();
    let epic = store
        .add_epic(epic_draft("E"), at("2026-09-25T09:00:00Z"))
        .unwrap();
    let finished = store
        .add_task(
            TaskDraft {
                wave: None,
                status: Status::Closed,
                evidence: Some("done".to_owned()),
                ..task_draft(&epic.id, "finished before the hold")
            },
            at("2026-09-25T09:01:00Z"),
        )
        .unwrap();
    let dependent = store
        .add_task(
            blocked_draft(&epic.id, "dependent"),
            at("2026-09-25T09:02:00Z"),
        )
        .unwrap();
    store
        .link_blocks(
            BlocksEdge::TaskToTask {
                from: finished.id.clone(),
                to: dependent.id.clone(),
            },
            at("2026-09-25T09:03:00Z"),
        )
        .unwrap();
    let unrelated = store
        .add_task(
            task_draft(&epic.id, "unrelated"),
            at("2026-09-25T09:04:00Z"),
        )
        .unwrap();

    // A terminal write to an endpoint the task does not hold releases
    // nothing: this is a deliberate hold after its edge finished.
    store
        .close_task(
            unrelated.id,
            at("2026-09-25T09:05:00Z"),
            closed_patch(),
            None,
        )
        .unwrap();
    assert_eq!(
        store.graph().task(&dependent.id).unwrap().status,
        Status::Blocked
    );

    // Writing the finished endpoint itself runs the sweep and heals the
    // crash-window shape: the dependent reopens.
    store
        .update_task(
            finished.id.clone(),
            at("2026-09-25T09:06:00Z"),
            TaskPatch {
                wave: None,
                title: Some("finished before the hold, renamed".to_owned()),
                ..TaskPatch::default()
            },
        )
        .unwrap();
    let reopened = store.graph().task(&dependent.id).unwrap();
    assert_eq!(reopened.status, Status::Open);
    assert_eq!(reopened.note, None);
}
