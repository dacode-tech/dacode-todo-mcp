//! The handover family's suite (D33): `handover_add`/`handover_show`/
//! `handover_list` through the protocol, plus the latest-per-scope rule,
//! the §10 list order, the exactly-one-scope and id faults, and the
//! graph_show wave handover.
//!
//! The split follows the cluster's clock discipline (the node suite's
//! doc): the two reads are clock-free against the fixture, so they are
//! golden-pinned; `handover_add` stamps `created` from the server's one
//! clock read, so its success response asserts in-test around the
//! extracted stamp and the reopen proves the write on disk. Error
//! responses are clock-free and assert through the carrier helper.

use serde_json::json;
use todo_store::Store;

use crate::common::{assert_carrier, assert_golden, call, drive, fixture, structured};
use crate::reopened;

// =================================================================
// The suite-local stamp extractor — the node suite's pattern
// =================================================================

/// The length of a canonical timestamp on the wire — the 30-byte RFC
/// 3339 UTC form with the nine-digit fraction.
const TIMESTAMP_LEN: usize = 30;

/// Extracts the clock-stamped `created` value from one response line;
/// the plain quotes cannot match the text mirror's escaped spelling.
fn created_of(response: &str) -> String {
    let needle = r#""created":""#;
    let start = response
        .find(needle)
        .unwrap_or_else(|| panic!("the response carries {needle}: {response}"))
        + needle.len();
    response[start..start + TIMESTAMP_LEN].to_owned()
}

// =================================================================
// handover_show
// =================================================================

/// `handover_show`'s request order: the three recorded scopes, the
/// unknown scope, the live-but-unrecorded wave, the cross-repo scope,
/// both and neither scope, the malformed ids, the unknown repo and an
/// unknown argument field.
fn handover_show_requests() -> Vec<String> {
    vec![
        call(
            2,
            "handover_show",
            r#"{"repo":"fixture","epic":"fixture:E1"}"#,
        ),
        call(
            3,
            "handover_show",
            r#"{"repo":"fixture","wave":"fixture:W1"}"#,
        ),
        call(
            4,
            "handover_show",
            r#"{"repo":"fixture","epic":"fixture:E2"}"#,
        ),
        call(
            5,
            "handover_show",
            r#"{"repo":"fixture","epic":"fixture:E9"}"#,
        ),
        call(
            6,
            "handover_show",
            r#"{"repo":"fixture","wave":"fixture:W9"}"#,
        ),
        call(
            7,
            "handover_show",
            r#"{"repo":"fixture","epic":"alpha:E1"}"#,
        ),
        call(
            8,
            "handover_show",
            r#"{"repo":"fixture","epic":"fixture:E1","wave":"fixture:W1"}"#,
        ),
        call(9, "handover_show", r#"{"repo":"fixture"}"#),
        call(10, "handover_show", r#"{"repo":"fixture","epic":"bad"}"#),
        call(
            11,
            "handover_show",
            r#"{"repo":"fixture","wave":"fixture:E1"}"#,
        ),
        call(
            12,
            "handover_show",
            r#"{"repo":"nosuch","epic":"fixture:E1"}"#,
        ),
        call(
            13,
            "handover_show",
            r#"{"repo":"fixture","epic":"fixture:E1","epik":"x"}"#,
        ),
        // A live wave with no recording: unknown_id, not an empty answer.
        call(
            14,
            "handover_show",
            r#"{"repo":"fixture","wave":"fixture:W2"}"#,
        ),
    ]
}

/// `handover_show`'s request→response bytes, pinned: the three
/// recordings, the scope and id errors, and the codeless argument fault.
#[test]
fn handover_show_matches_its_golden() {
    let root = fixture();
    let driven = drive(root.path(), &handover_show_requests());
    assert!(
        driven.status.success(),
        "a completed handshake ends 0; stderr: {}",
        driven.stderr
    );
    assert_golden("handover_show.v1", driven.responses.concat().as_bytes());
}

// =================================================================
// handover_list
// =================================================================

/// `handover_list`'s request order: the repo scope, an unknown repo, a
/// malformed slug and an unknown argument field.
fn handover_list_requests() -> Vec<String> {
    vec![
        call(2, "handover_list", r#"{"repo":"fixture"}"#),
        call(3, "handover_list", r#"{"repo":"nosuch"}"#),
        call(4, "handover_list", r#"{"repo":"Bad!"}"#),
        call(
            5,
            "handover_list",
            r#"{"repo":"fixture","epic":"fixture:E1"}"#,
        ),
    ]
}

/// `handover_list`'s request→response bytes, pinned: the fixture's three
/// recordings in §10's scope order — H1, H3, H2, not creation order.
#[test]
fn handover_list_matches_its_golden() {
    let root = fixture();
    let driven = drive(root.path(), &handover_list_requests());
    assert!(
        driven.status.success(),
        "a completed handshake ends 0; stderr: {}",
        driven.stderr
    );
    assert_golden("handover_list.v1", driven.responses.concat().as_bytes());
}

/// The order is `(scope kind, scope id, handover id)`: H3's epic scope
/// sorts before H2's wave scope even though H2 was recorded first, and
/// the row payload carries the scope and the recording's creation
/// instant.
#[test]
fn handover_list_orders_by_scope_then_id() {
    let root = fixture();
    let driven = drive(
        root.path(),
        &[call(2, "handover_list", r#"{"repo":"fixture"}"#)],
    );
    let wire = structured(&driven.responses[0]);
    let rows = wire["handovers"].as_array().expect("the rows");
    let ids: Vec<&str> = rows
        .iter()
        .map(|row| row["id"].as_str().expect("a handover id"))
        .collect();
    assert_eq!(ids, ["fixture:H1", "fixture:H3", "fixture:H2"]);
    assert_eq!(
        rows[0]["scope"],
        json!({"kind": "epic", "id": "fixture:E1"})
    );
    assert_eq!(
        rows[1]["scope"],
        json!({"kind": "epic", "id": "fixture:E2"})
    );
    assert_eq!(
        rows[2]["scope"],
        json!({"kind": "wave", "id": "fixture:W1"})
    );
    assert_eq!(rows[0]["created"], json!("2026-10-01T08:03:50.000000000Z"));
    assert_eq!(rows[1]["created"], json!("2026-10-01T08:04:00.000000000Z"));
    assert_eq!(rows[2]["created"], json!("2026-10-01T08:03:55.000000000Z"));
}

// =================================================================
// handover_add: the latest-per-scope rule and the fault arms
// =================================================================

/// `handover_add` then `handover_show`: the new recording is the
/// latest for its scope, on both scope kinds, and lands on disk. The
/// scope/id faults are all before any write.
#[test]
fn handover_add_then_show_returns_the_latest_recording() {
    let root = fixture();
    let driven = drive(
        root.path(),
        &[
            call(
                2,
                "handover_add",
                r#"{"repo":"fixture","epic":"fixture:E1","workspace":"main","landed":"the epic slice","next_step":"the next slice","blocked_on":"nothing","unverified":"the wire"}"#,
            ),
            call(
                3,
                "handover_show",
                r#"{"repo":"fixture","epic":"fixture:E1"}"#,
            ),
            call(
                4,
                "handover_add",
                r#"{"repo":"fixture","wave":"fixture:W1","workspace":"lane","landed":"the lane slice","next_step":"the next slice","blocked_on":"nothing","unverified":"the wire"}"#,
            ),
            call(
                5,
                "handover_show",
                r#"{"repo":"fixture","wave":"fixture:W1"}"#,
            ),
            // Both scopes, then neither: one refusal, before any write.
            call(
                6,
                "handover_add",
                r#"{"repo":"fixture","epic":"fixture:E1","wave":"fixture:W1","workspace":"w","landed":"l","next_step":"n","blocked_on":"b","unverified":"u"}"#,
            ),
            call(
                7,
                "handover_add",
                r#"{"repo":"fixture","workspace":"w","landed":"l","next_step":"n","blocked_on":"b","unverified":"u"}"#,
            ),
            // The scope target and slug checks, then the id parses.
            call(
                8,
                "handover_add",
                r#"{"repo":"fixture","epic":"fixture:E9","workspace":"w","landed":"l","next_step":"n","blocked_on":"b","unverified":"u"}"#,
            ),
            call(
                9,
                "handover_add",
                r#"{"repo":"fixture","wave":"alpha:W1","workspace":"w","landed":"l","next_step":"n","blocked_on":"b","unverified":"u"}"#,
            ),
            call(
                10,
                "handover_add",
                r#"{"repo":"fixture","epic":"bad","workspace":"w","landed":"l","next_step":"n","blocked_on":"b","unverified":"u"}"#,
            ),
            call(
                11,
                "handover_add",
                r#"{"repo":"fixture","wave":"fixture:E1","workspace":"w","landed":"l","next_step":"n","blocked_on":"b","unverified":"u"}"#,
            ),
            call(
                12,
                "handover_add",
                r#"{"repo":"nosuch","epic":"fixture:E1","workspace":"w","landed":"l","next_step":"n","blocked_on":"b","unverified":"u"}"#,
            ),
        ],
    );
    assert!(
        driven.status.success(),
        "a completed handshake ends 0; stderr: {}",
        driven.stderr
    );

    // Success: H4 (the fourth recording), every field in declaration
    // order and `created` the canonical 30-byte stamp.
    let stamp = created_of(&driven.responses[0]);
    let added = structured(&driven.responses[0]);
    assert_eq!(
        added,
        json!({
            "id": "fixture:H4",
            "repo": "fixture",
            "scope": {"kind": "epic", "id": "fixture:E1"},
            "workspace": "main",
            "landed": "the epic slice",
            "next_step": "the next slice",
            "blocked_on": "nothing",
            "unverified": "the wire",
            "created": stamp,
        })
    );
    // The latest-per-scope rule: show answers the new recording, not
    // the fixture's H1.
    let shown = structured(&driven.responses[1]);
    assert_eq!(shown["id"], json!("fixture:H4"));

    let wave_stamp = created_of(&driven.responses[2]);
    let wave = structured(&driven.responses[2]);
    assert_eq!(
        wave,
        json!({
            "id": "fixture:H5",
            "repo": "fixture",
            "scope": {"kind": "wave", "id": "fixture:W1"},
            "workspace": "lane",
            "landed": "the lane slice",
            "next_step": "the next slice",
            "blocked_on": "nothing",
            "unverified": "the wire",
            "created": wave_stamp,
        })
    );
    let shown = structured(&driven.responses[3]);
    assert_eq!(shown["id"], json!("fixture:H5"));

    // The scope shape and id faults, all clock-free.
    let exactly_one = "exactly one of `epic` or `wave` must be given";
    assert_carrier(&driven.responses[4], "invalid", exactly_one);
    assert_carrier(&driven.responses[5], "invalid", exactly_one);
    assert_carrier(&driven.responses[6], "unknown_id", "unknown id: fixture:E9");
    assert_carrier(
        &driven.responses[7],
        "orphan_not_allowed",
        "node alpha:W1 would be orphaned",
    );
    assert_carrier(&driven.responses[8], "invalid", "invalid node id: \"bad\"");
    assert_carrier(
        &driven.responses[9],
        "invalid",
        "invalid node id: \"fixture:E1\"",
    );
    assert_carrier(&driven.responses[10], "unknown_id", "unknown id: nosuch");

    // The writes landed on disk: H4 and H5 with their scopes.
    let store = reopened(root.path());
    let h4 = store
        .graph()
        .handover(&"fixture:H4".parse().unwrap())
        .expect("H4 is on disk");
    assert_eq!(
        h4.scope,
        todo_domain::HandoverScope::Epic {
            id: "fixture:E1".parse().unwrap()
        }
    );
    let h5 = store
        .graph()
        .handover(&"fixture:H5".parse().unwrap())
        .expect("H5 is on disk");
    assert_eq!(
        h5.scope,
        todo_domain::HandoverScope::Wave {
            id: "fixture:W1".parse().unwrap()
        }
    );
}

/// The five named fields are required: a missing one is rmcp's own
/// codeless argument fault, and the unknown-field rejection is the same
/// shape — neither reaches the tool body.
#[test]
fn handover_add_requires_the_five_fields_and_rejects_unknown_ones() {
    let root = fixture();
    let driven = drive(
        root.path(),
        &[
            call(
                2,
                "handover_add",
                r#"{"repo":"fixture","epic":"fixture:E1","workspace":"main","landed":"l","next_step":"n","blocked_on":"b"}"#,
            ),
            call(
                3,
                "handover_add",
                r#"{"repo":"fixture","epic":"fixture:E1","workspace":"main","landed":"l","next_step":"n","blocked_on":"b","unverified":"u","extra":true}"#,
            ),
        ],
    );
    assert!(
        driven.status.success(),
        "a completed handshake ends 0; stderr: {}",
        driven.stderr
    );
    for response in &driven.responses {
        let value: serde_json::Value =
            serde_json::from_str(response).expect("the response line is JSON");
        assert_eq!(value["result"]["isError"], json!(true), "{response}");
        assert!(
            value["result"]["structuredContent"]["code"].is_null(),
            "argument faults are codeless: {response}"
        );
    }
}
