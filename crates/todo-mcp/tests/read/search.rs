//! `search`'s suite (§6.5, D34): the tool through the protocol —
//! request bytes in, response bytes out, never by calling the handler
//! around it (§10) — with one golden holding the full JSON-RPC
//! response lines in the request order the builder below documents.
//!
//! The golden pins the bytes (order, fields, snippets, the cap, the
//! error carriers); the domain agreement test pins the semantics
//! against the domain's own query computed in-process over the same
//! fixture, so a wire shape that is deterministic but wrong cannot
//! pass; the determinism test sends the same request twice and
//! compares bytes (§8).

use std::str::FromStr;

use serde_json::{Value, json};
use todo_domain::{
    HandoverScope, RepoSlug, SearchFilter, SearchHit, SearchQuery, SearchScope, Status, TaskKind,
};
use todo_store::{DataRoot, Store};

use crate::common::{assert_golden, call, drive, fixture, structured};

/// `search`'s request order: the success shapes (bare and prefixed
/// patterns, the three scopes, the filters alone and ANDed, the limit
/// and zero, the default-limit cap, inline flags), then the error shapes
/// (unknown repo, bad slug, unknown filters, malformed filter ids,
/// invalid patterns with and without a repo, a bad scope spelling, an
/// unknown argument field).
fn search_requests() -> Vec<String> {
    vec![
        call(2, "search", r#"{"repo":"fixture","query":"land"}"#),
        call(3, "search", r#"{"repo":"fixture","query":"Wire"}"#),
        call(4, "search", r#"{"repo":"fixture","query":"title:Wire"}"#),
        call(5, "search", r#"{"repo":"fixture","query":"ref:FIX"}"#),
        call(
            6,
            "search",
            r#"{"repo":"fixture","query":"id:U1$","scope":"tasks"}"#,
        ),
        call(
            7,
            "search",
            r#"{"repo":"fixture","query":"landed:landed","scope":"handovers"}"#,
        ),
        call(
            8,
            "search",
            r#"{"repo":"fixture","query":"land","scope":"tasks"}"#,
        ),
        call(
            9,
            "search",
            r#"{"repo":"fixture","query":"land","scope":"handovers"}"#,
        ),
        call(
            10,
            "search",
            r#"{"repo":"fixture","query":"land","limit":2}"#,
        ),
        call(
            11,
            "search",
            r#"{"repo":"fixture","query":"land","limit":0}"#,
        ),
        call(
            12,
            "search",
            r#"{"repo":"fixture","query":"land","epic":"fixture:E1"}"#,
        ),
        call(
            13,
            "search",
            r#"{"repo":"fixture","query":"land","wave":"fixture:W1"}"#,
        ),
        call(
            14,
            "search",
            r#"{"repo":"fixture","query":"land","epic":"fixture:E1","wave":"fixture:W1"}"#,
        ),
        call(
            15,
            "search",
            r#"{"repo":"fixture","query":"land","status":"closed"}"#,
        ),
        call(
            16,
            "search",
            r#"{"repo":"fixture","query":"runway","kind":"debt"}"#,
        ),
        call(
            17,
            "search",
            r#"{"repo":"fixture","query":"runway","status":"deferred"}"#,
        ),
        call(
            18,
            "search",
            r#"{"repo":"fixture","query":"runway","scope":"handovers"}"#,
        ),
        call(19, "search", r#"{"repo":"fixture","query":"(?i)LAND"}"#),
        call(30, "search", r#"{"repo":"fixture","query":"fixture"}"#),
        call(20, "search", r#"{"repo":"nosuch","query":"x"}"#),
        call(21, "search", r#"{"repo":"Bad!","query":"x"}"#),
        call(
            22,
            "search",
            r#"{"repo":"fixture","query":"x","epic":"fixture:E9"}"#,
        ),
        call(
            23,
            "search",
            r#"{"repo":"fixture","query":"x","wave":"fixture:W9"}"#,
        ),
        call(
            24,
            "search",
            r#"{"repo":"fixture","query":"x","epic":"fixture:U1"}"#,
        ),
        call(
            25,
            "search",
            r#"{"repo":"fixture","query":"x","wave":"fixture:E1"}"#,
        ),
        call(26, "search", r#"{"repo":"fixture","query":"("}"#),
        call(27, "search", r#"{"repo":"nosuch","query":"("}"#),
        call(
            28,
            "search",
            r#"{"repo":"fixture","query":"x","scope":"everything"}"#,
        ),
        call(
            29,
            "search",
            r#"{"repo":"fixture","query":"x","querry":"y"}"#,
        ),
    ]
}

#[test]
fn search_matches_its_golden() {
    let root = fixture();
    let driven = drive(root.path(), &search_requests());
    assert!(
        driven.status.success(),
        "a completed handshake ends 0; stderr: {}",
        driven.stderr
    );
    assert_golden("search.v1", driven.responses.concat().as_bytes());
}

// =================================================================
// The domain agreement
// =================================================================

/// The wire agrees with the domain, hit for hit, over the same fixture:
/// the domain's query computed in-process (after the drive — the
/// advisory lock is per process) against the parsed wire responses.
#[test]
fn the_wire_agrees_with_the_domain_over_the_same_fixture() {
    let root = fixture();
    let driven = drive(
        root.path(),
        &[
            call(2, "search", r#"{"repo":"fixture","query":"land"}"#),
            call(3, "search", r#"{"repo":"fixture","query":"Wire"}"#),
            call(4, "search", r#"{"repo":"fixture","query":"ref:FIX"}"#),
            call(
                5,
                "search",
                r#"{"repo":"fixture","query":"land","epic":"fixture:E1"}"#,
            ),
            call(
                6,
                "search",
                r#"{"repo":"fixture","query":"land","wave":"fixture:W1"}"#,
            ),
            call(
                7,
                "search",
                r#"{"repo":"fixture","query":"runway","kind":"debt"}"#,
            ),
            call(
                8,
                "search",
                r#"{"repo":"fixture","query":"land","limit":2}"#,
            ),
            call(9, "search", r#"{"repo":"fixture","query":"(?i)LAND"}"#),
        ],
    );
    // The drive's server has exited, so its locks are released and the
    // test process may open the store itself.
    let store = DataRoot::new(root.path())
        .open(&RepoSlug::from_str("fixture").unwrap())
        .unwrap();
    let graph = store.graph();

    let cases = [
        (
            &driven.responses[0],
            SearchQuery::compile("land", SearchScope::All, SearchFilter::default()).unwrap(),
            20,
        ),
        (
            &driven.responses[1],
            SearchQuery::compile("Wire", SearchScope::All, SearchFilter::default()).unwrap(),
            20,
        ),
        (
            &driven.responses[2],
            SearchQuery::compile("ref:FIX", SearchScope::All, SearchFilter::default()).unwrap(),
            20,
        ),
        (
            &driven.responses[3],
            SearchQuery::compile(
                "land",
                SearchScope::All,
                SearchFilter {
                    epic: Some("fixture:E1".parse().unwrap()),
                    ..Default::default()
                },
            )
            .unwrap(),
            20,
        ),
        (
            &driven.responses[4],
            SearchQuery::compile(
                "land",
                SearchScope::All,
                SearchFilter {
                    wave: Some("fixture:W1".parse().unwrap()),
                    ..Default::default()
                },
            )
            .unwrap(),
            20,
        ),
        (
            &driven.responses[5],
            SearchQuery::compile(
                "runway",
                SearchScope::All,
                SearchFilter {
                    kind: Some(TaskKind::Debt),
                    ..Default::default()
                },
            )
            .unwrap(),
            20,
        ),
        (
            &driven.responses[6],
            SearchQuery::compile("land", SearchScope::All, SearchFilter::default()).unwrap(),
            2,
        ),
        (
            &driven.responses[7],
            SearchQuery::compile("(?i)LAND", SearchScope::All, SearchFilter::default()).unwrap(),
            20,
        ),
    ];
    for (response, query, limit) in cases {
        let wire = structured(response);
        let answer = graph.search(&query, limit).unwrap();
        assert_hits(&wire["hits"], &answer);
    }

    // The status filter narrows tasks only. `archive` under `closed`
    // keeps the one closed matching task (U6) and drops the deferred
    // ones; `land` under `closed` keeps the handover half untouched.
    let closed_archive = SearchQuery::compile(
        "archive",
        SearchScope::All,
        SearchFilter {
            status: Some(Status::Closed),
            ..Default::default()
        },
    )
    .unwrap();
    let answer = graph.search(&closed_archive, 20).unwrap();
    assert_eq!(answer.len(), 1);
    assert_eq!(answer[0].id, "fixture:U6");

    let closed_land = SearchQuery::compile(
        "land",
        SearchScope::All,
        SearchFilter {
            status: Some(Status::Closed),
            ..Default::default()
        },
    )
    .unwrap();
    let answer = graph.search(&closed_land, 20).unwrap();
    assert_eq!(
        answer.len(),
        3,
        "the handover half survives the status filter"
    );
    assert!(
        answer
            .iter()
            .all(|hit| hit.kind == todo_domain::SearchHitKind::Handover)
    );
}

/// Asserts one wire hit list against the domain's answer, field for
/// field — the scope key absent for tasks, present for handovers.
fn assert_hits(wire: &Value, answer: &[SearchHit]) {
    let hits = wire.as_array().expect("the hits are an array");
    assert_eq!(hits.len(), answer.len());
    for (hit, expected) in hits.iter().zip(answer) {
        assert_eq!(hit["id"], json!(expected.id));
        assert_eq!(hit["kind"], json!(expected.kind.as_str()));
        let scope = match &expected.scope {
            Some(HandoverScope::Epic { id }) => {
                json!({"kind": "epic", "id": id.to_string()})
            }
            Some(HandoverScope::Wave { id }) => {
                json!({"kind": "wave", "id": id.to_string()})
            }
            None => Value::Null,
        };
        match &expected.scope {
            Some(_) => assert_eq!(hit["scope"], scope),
            None => assert!(
                !hit.as_object().expect("a hit object").contains_key("scope"),
                "a task hit carries no scope key"
            ),
        }
        let fields: Vec<&str> = expected.fields.iter().map(|field| field.as_str()).collect();
        assert_eq!(hit["fields"], json!(fields));
        assert_eq!(hit["snippet"], json!(expected.snippet));
    }
}

// =================================================================
// The invalid pattern
// =================================================================

/// An invalid pattern is §6.1's `invalid` naming the regex engine's
/// parse error, and the pattern compiles before the repo resolves, so
/// the answer does not depend on whether the named repo exists.
#[test]
fn an_invalid_pattern_is_a_structured_argument_fault_before_the_repo() {
    let root = fixture();
    let driven = drive(
        root.path(),
        &[
            call(2, "search", r#"{"repo":"fixture","query":"("}"#),
            call(3, "search", r#"{"repo":"nosuch","query":"title:("}"#),
        ],
    );
    assert!(
        driven.status.success(),
        "a completed handshake ends 0; stderr: {}",
        driven.stderr
    );
    for (response, pattern) in [
        (&driven.responses[0], r#""(""#),
        (&driven.responses[1], r#""(""#),
    ] {
        let value: Value = serde_json::from_str(response).expect("the response line is JSON");
        assert_eq!(value["result"]["isError"], json!(true), "{response}");
        assert_eq!(
            value["result"]["structuredContent"]["code"],
            json!("invalid"),
            "{response}"
        );
        let message = value["result"]["structuredContent"]["message"]
            .as_str()
            .expect("the message");
        assert!(
            message.contains("invalid search pattern"),
            "the fault names the pattern: {message}"
        );
        assert!(
            message.contains("regex parse error"),
            "the fault names the engine's parse error: {message}"
        );
        assert!(message.contains(pattern), "the stripped pattern: {message}");
        // D15's mirror: the same JSON into the text block.
        let mirror = value["result"]["content"][0]["text"]
            .as_str()
            .expect("the text mirror");
        let mirrored: Value = serde_json::from_str(mirror).expect("the mirror is JSON");
        assert_eq!(mirrored, value["result"]["structuredContent"]);
    }
}

// =================================================================
// Determinism
// =================================================================

/// The same request sent twice answers byte-identical responses (§8) —
/// twice within one session and across two fresh spawns.
#[test]
fn the_same_search_twice_answers_byte_identical_responses() {
    let root = fixture();
    let request = call(2, "search", r#"{"repo":"fixture","query":"land"}"#);
    let driven = drive(root.path(), &[request.clone(), request.clone()]);
    assert_eq!(driven.responses[0], driven.responses[1]);
    let again = drive(root.path(), &[request]);
    assert_eq!(driven.responses[0], again.responses[0]);
}
