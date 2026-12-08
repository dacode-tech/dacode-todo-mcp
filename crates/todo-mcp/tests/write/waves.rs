//! The wave family's suite (D32): `wave_add`/`wave_list`/`wave_update`
//! through the protocol, plus the task `wave` field on `task_add` and
//! `task_update` and its error cases. Waves carry no timestamps, so
//! every wave response is clock-free and golden-pinned; the task
//! writer's stamped responses assert in-test around the extracted
//! stamp, the node suite's pattern.

use serde_json::json;
use todo_store::Store;

use crate::common::{assert_carrier, call, drive, fixture, structured};
use crate::reopened;

/// `wave_add`'s request order: two adds (the reference sort visible),
/// an unknown repo, a malformed slug, an invalid status spelling, an
/// unknown argument field.
fn wave_add_requests() -> Vec<String> {
    vec![
        call(
            2,
            "wave_add",
            r#"{"repo":"fixture","title":"Third wave","description":"A third lane.","status":"open","references":[{"kind":"url","target":"https://lane.example"},{"kind":"tracker","target":"FIX-9","note":"the lane"}]}"#,
        ),
        call(
            3,
            "wave_add",
            r#"{"repo":"fixture","title":"Fourth wave","description":"","status":"in_work"}"#,
        ),
        call(
            4,
            "wave_add",
            r#"{"repo":"nosuch","title":"x","description":"","status":"open"}"#,
        ),
        call(
            5,
            "wave_add",
            r#"{"repo":"Bad!","title":"x","description":"","status":"open"}"#,
        ),
        call(
            6,
            "wave_add",
            r#"{"repo":"fixture","title":"x","description":"","status":"nope"}"#,
        ),
        call(
            7,
            "wave_add",
            r#"{"repo":"fixture","titel":"x","description":"","status":"open"}"#,
        ),
    ]
}

/// `wave_add`'s request→response bytes, pinned.
#[test]
fn wave_add_matches_its_golden() {
    let root = fixture();
    let driven = drive(root.path(), &wave_add_requests());
    assert!(
        driven.status.success(),
        "a completed handshake ends 0; stderr: {}",
        driven.stderr
    );
    crate::common::assert_golden("wave_add.v1", driven.responses.concat().as_bytes());
}

/// `wave_list`'s request order: the repo scope, an unknown repo, a
/// malformed slug, an unknown argument field.
fn wave_list_requests() -> Vec<String> {
    vec![
        call(2, "wave_list", r#"{"repo":"fixture"}"#),
        call(3, "wave_list", r#"{"repo":"nosuch"}"#),
        call(4, "wave_list", r#"{"repo":"Bad!"}"#),
        call(5, "wave_list", r#"{"repo":"fixture","epic":"fixture:E1"}"#),
    ]
}

/// `wave_list`'s request→response bytes, pinned: the fixture's two
/// waves as id+title rows, ascending id.
#[test]
fn wave_list_matches_its_golden() {
    let root = fixture();
    let driven = drive(root.path(), &wave_list_requests());
    assert!(
        driven.status.success(),
        "a completed handshake ends 0; stderr: {}",
        driven.stderr
    );
    crate::common::assert_golden("wave_list.v1", driven.responses.concat().as_bytes());
}

/// `wave_update`'s request order: a title patch; status and
/// description together; references replaced; the empty no-op; an
/// unknown wave; a cross-repo wave; an unknown repo; a malformed wave
/// id; an unknown field.
fn wave_update_requests() -> Vec<String> {
    vec![
        call(
            2,
            "wave_update",
            r#"{"repo":"fixture","wave":"fixture:W1","title":"Sensor lane amended"}"#,
        ),
        call(
            3,
            "wave_update",
            r#"{"repo":"fixture","wave":"fixture:W1","status":"open","description":"The amended lane."}"#,
        ),
        call(
            4,
            "wave_update",
            r#"{"repo":"fixture","wave":"fixture:W1","references":[{"kind":"spec","target":"todo-mcp-design.md §6"},{"kind":"tracker","target":"FIX-9","note":"the lane"}]}"#,
        ),
        call(
            5,
            "wave_update",
            r#"{"repo":"fixture","wave":"fixture:W1"}"#,
        ),
        call(
            6,
            "wave_update",
            r#"{"repo":"fixture","wave":"fixture:W9","title":"x"}"#,
        ),
        call(
            7,
            "wave_update",
            r#"{"repo":"fixture","wave":"alpha:W1","title":"x"}"#,
        ),
        call(
            8,
            "wave_update",
            r#"{"repo":"nosuch","wave":"fixture:W1","title":"x"}"#,
        ),
        call(
            9,
            "wave_update",
            r#"{"repo":"fixture","wave":"fixture:E1","title":"x"}"#,
        ),
        call(
            10,
            "wave_update",
            r#"{"repo":"fixture","wave":"fixture:W1","titel":"x"}"#,
        ),
    ]
}

/// `wave_update`'s request→response bytes, pinned: the patches over
/// W1, the empty no-op, and the error shapes.
#[test]
fn wave_update_matches_its_golden() {
    let root = fixture();
    let driven = drive(root.path(), &wave_update_requests());
    assert!(
        driven.status.success(),
        "a completed handshake ends 0; stderr: {}",
        driven.stderr
    );
    crate::common::assert_golden("wave_update.v1", driven.responses.concat().as_bytes());
}

/// The task `wave` field: `task_add` sets it, an unknown/cross-repo
/// wave is `unknown_id` before anything is written, a malformed wave
/// is `invalid`, and `task_update` is the three-state optional — set,
/// clear, untouched — with the same errors on the set arm.
#[test]
fn the_task_wave_field_is_set_cleared_and_validated() {
    let root = fixture();
    let driven = drive(
        root.path(),
        &[
            call(
                2,
                "task_add",
                r#"{"repo":"fixture","epic":"fixture:E1","wave":"fixture:W1","kind":"task","title":"Lane task","body":"","status":"open","verify":"cargo test"}"#,
            ),
            call(
                3,
                "task_add",
                r#"{"repo":"fixture","epic":"fixture:E1","wave":"fixture:W9","kind":"task","title":"x","body":"","status":"open","verify":"cargo test"}"#,
            ),
            call(
                4,
                "task_add",
                r#"{"repo":"fixture","epic":"fixture:E1","wave":"alpha:W1","kind":"task","title":"x","body":"","status":"open","verify":"cargo test"}"#,
            ),
            call(
                5,
                "task_add",
                r#"{"repo":"fixture","epic":"fixture:E1","wave":"fixture:E1","kind":"task","title":"x","body":"","status":"open","verify":"cargo test"}"#,
            ),
            call(
                6,
                "task_update",
                r#"{"repo":"fixture","task":"fixture:U2","wave":"fixture:W2"}"#,
            ),
            call(
                7,
                "task_update",
                r#"{"repo":"fixture","task":"fixture:U2","wave":null}"#,
            ),
            call(
                8,
                "task_update",
                r#"{"repo":"fixture","task":"fixture:U2","wave":"fixture:W9"}"#,
            ),
            call(
                9,
                "task_update",
                r#"{"repo":"fixture","task":"fixture:U2","wave":"alpha:W1"}"#,
            ),
            call(
                10,
                "task_add",
                r#"{"repo":"fixture","epic":"fixture:E9","wave":"fixture:W9","kind":"task","title":"x","body":"","status":"open","verify":"cargo test"}"#,
            ),
            call(
                11,
                "task_add",
                r#"{"repo":"fixture","epic":"fixture:E9","wave":"bad","kind":"task","title":"x","body":"","status":"open","verify":"cargo test"}"#,
            ),
            call(
                12,
                "task_update",
                r#"{"repo":"fixture","task":"fixture:U99","wave":"fixture:W9"}"#,
            ),
            call(
                13,
                "task_update",
                r#"{"repo":"fixture","task":"fixture:U2","wave":"bad"}"#,
            ),
        ],
    );
    assert!(
        driven.status.success(),
        "a completed handshake ends 0; stderr: {}",
        driven.stderr
    );
    // The add answer carries the wave and the extracted stamp pair.
    let wave = structured(&driven.responses[0]);
    assert_eq!(wave["wave"], json!("fixture:W1"));
    assert_eq!(wave["id"], json!("fixture:U22"));
    // The three error shapes, all before any write; the peeked id is
    // never committed, so every add error names U22.
    assert_carrier(&driven.responses[1], "unknown_id", "unknown id: fixture:W9");
    assert_carrier(&driven.responses[2], "unknown_id", "unknown id: alpha:W1");
    assert_carrier(
        &driven.responses[3],
        "invalid",
        "invalid node id: \"fixture:E1\"",
    );
    // Set, clear, then the error arms.
    let set = structured(&driven.responses[4]);
    assert_eq!(set["wave"], json!("fixture:W2"));
    let cleared = structured(&driven.responses[5]);
    assert_eq!(cleared["wave"], json!(null));
    assert_carrier(&driven.responses[6], "unknown_id", "unknown id: fixture:W9");
    assert_carrier(&driven.responses[7], "unknown_id", "unknown id: alpha:W1");
    // Authority and precedence: the store's epic/task check wins over
    // the wave's existence; a malformed wave is the wire's parse fault
    // before the store is reached. A re-introduced wire-side wave
    // pre-check would flip these.
    assert_carrier(&driven.responses[8], "unknown_id", "unknown id: fixture:E9");
    assert_carrier(&driven.responses[9], "invalid", "invalid node id: \"bad\"");
    assert_carrier(
        &driven.responses[10],
        "unknown_id",
        "unknown id: fixture:U99",
    );
    assert_carrier(&driven.responses[11], "invalid", "invalid node id: \"bad\"");

    // The wave rides the persisted task.
    let store = reopened(root.path());
    let task = store
        .graph()
        .task(&"fixture:U22".parse().unwrap())
        .expect("U22 is on disk");
    assert_eq!(
        task.wave.as_ref().map(ToString::to_string),
        Some("fixture:W1".to_owned())
    );
    let u2 = store.graph().task(&"fixture:U2".parse().unwrap()).unwrap();
    assert_eq!(u2.wave, None);
}
