//! The §6.5 search suite (D34): prefix parsing, invalid patterns, the
//! filters and scopes, canonical order, the snippet rule, the cap and
//! determinism, each pinned against the public query surface.

use crate::node::HandoverScope;
use crate::reference::{Reference, ReferenceKind, References};
use crate::status::{Status, TaskKind};
use crate::{
    HandoverDraft, HandoverId, SEARCH_LIMIT_CAP, SEARCH_SNIPPET_CHARS, SearchField, SearchFilter,
    SearchHit, SearchHitKind, SearchQuery, SearchScope, TaskDraft, ValueError,
};

use super::*;

fn query(query: &str) -> SearchQuery {
    SearchQuery::compile(query, SearchScope::All, SearchFilter::default()).unwrap()
}

fn ids(hits: &[SearchHit]) -> Vec<String> {
    hits.iter().map(|hit| hit.id.clone()).collect()
}

fn fields(hit: &SearchHit) -> Vec<&'static str> {
    hit.fields.iter().map(|field| field.as_str()).collect()
}

fn reference(kind: ReferenceKind, target: &str, note: Option<&str>) -> Reference {
    Reference::new(kind, target.to_owned(), note.map(str::to_owned)).unwrap()
}

fn draft(epic: u64, kind: TaskKind, status: Status, title: &str) -> TaskDraft {
    TaskDraft {
        wave: None,
        epic: epic_id(epic),
        kind,
        title: title.to_owned(),
        body: String::new(),
        status,
        verify: Some("cargo test -p todo-domain -- graph".to_owned()),
        evidence: None,
        note: None,
        references: References::new(),
        priority: None,
        until: None,
        estimate: None,
    }
}

/// One task exercising every field prefix: each field carries its own
/// `marker`-bearing text, so a prefixed query can only hit its field.
fn all_fields_task(graph: &mut Graph) -> TaskId {
    let mut references = References::new();
    references
        .insert(reference(
            ReferenceKind::Tracker,
            "FIX-marker",
            Some("the tracker note"),
        ))
        .unwrap();
    graph
        .add_task(
            TaskDraft {
                body: "alpha marker body".to_owned(),
                note: Some("note marker".to_owned()),
                evidence: Some("evidence marker".to_owned()),
                references,
                ..draft(1, TaskKind::Task, Status::Open, "Wire the sensor")
            },
            at(1),
        )
        .unwrap()
        .id
}

fn handover_with_all_fields(graph: &mut Graph, scope: HandoverScope) -> HandoverId {
    graph
        .add_handover(
            HandoverDraft {
                scope,
                workspace: "workspace marker".to_owned(),
                landed: "landed marker".to_owned(),
                next_step: "next marker".to_owned(),
                blocked_on: "blocked marker".to_owned(),
                unverified: "unverified marker".to_owned(),
            },
            at(2),
        )
        .unwrap()
        .id
}

#[test]
fn search_each_field_prefix_narrows_to_its_field() {
    let mut graph = graph_with_epics(1);
    let task_id = all_fields_task(&mut graph);
    let handover_id = handover_with_all_fields(&mut graph, HandoverScope::Epic { id: epic_id(1) });

    let expected = [
        (
            "title:Wire",
            SearchField::Title,
            "Wire the sensor".to_owned(),
        ),
        (
            "body:alpha",
            SearchField::Body,
            "alpha marker body".to_owned(),
        ),
        ("note:marker", SearchField::Note, "note marker".to_owned()),
        (
            "evidence:marker",
            SearchField::Evidence,
            "evidence marker".to_owned(),
        ),
        ("ref:FIX", SearchField::Ref, "FIX-marker".to_owned()),
        ("id:U1", SearchField::Id, task_id.to_string()),
    ];
    for (pattern, field, snippet) in expected {
        let hits = graph.search(&query(pattern), 20).unwrap();
        assert_eq!(hits.len(), 1, "{pattern}");
        assert_eq!(hits[0].id, task_id.to_string(), "{pattern}");
        assert_eq!(hits[0].fields, vec![field], "{pattern}");
        assert_eq!(hits[0].snippet, snippet, "{pattern}");
        assert_eq!(hits[0].kind, SearchHitKind::Task);
        assert_eq!(hits[0].scope, None);
    }

    let handover_query = |pattern: &str| {
        SearchQuery::compile(pattern, SearchScope::Handovers, SearchFilter::default()).unwrap()
    };
    let expected = [
        (
            "workspace:marker",
            SearchField::Workspace,
            "workspace marker".to_owned(),
        ),
        (
            "landed:marker",
            SearchField::Landed,
            "landed marker".to_owned(),
        ),
        (
            "next_step:marker",
            SearchField::NextStep,
            "next marker".to_owned(),
        ),
        (
            "blocked_on:marker",
            SearchField::BlockedOn,
            "blocked marker".to_owned(),
        ),
        (
            "unverified:marker",
            SearchField::Unverified,
            "unverified marker".to_owned(),
        ),
        ("id:H1", SearchField::Id, handover_id.to_string()),
    ];
    for (pattern, field, snippet) in expected {
        let hits = graph.search(&handover_query(pattern), 20).unwrap();
        assert_eq!(hits.len(), 1, "{pattern}");
        assert_eq!(hits[0].fields, vec![field], "{pattern}");
        assert_eq!(hits[0].snippet, snippet, "{pattern}");
        assert_eq!(hits[0].kind, SearchHitKind::Handover);
        assert_eq!(hits[0].scope, Some(HandoverScope::Epic { id: epic_id(1) }));
    }

    // A bare pattern reports every matched field in canonical order,
    // tasks first.
    let hits = graph.search(&query("marker"), 20).unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].kind, SearchHitKind::Task);
    assert_eq!(
        fields(&hits[0]),
        ["body", "note", "evidence", "ref"],
        "canonical task field order, title absent"
    );
    assert_eq!(hits[1].kind, SearchHitKind::Handover);
    assert_eq!(
        fields(&hits[1]),
        [
            "workspace",
            "landed",
            "next_step",
            "blocked_on",
            "unverified"
        ]
    );
}

#[test]
fn search_prefix_recognition_is_exact_and_other_text_is_pattern() {
    let mut graph = graph_with_epics(1);
    graph
        .add_task(
            TaskDraft {
                body: "alpha:marker body".to_owned(),
                ..draft(1, TaskKind::Task, Status::Open, "marker title")
            },
            at(1),
        )
        .unwrap();

    // `alpha` is not a field name, so the colon is pattern content: only
    // the body carries the full text.
    let hits = graph.search(&query("alpha:marker"), 20).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(fields(&hits[0]), ["body"]);

    // A near-miss spelling is pattern content too, not a prefix.
    assert!(
        graph
            .search(&query("titles:marker"), 20)
            .unwrap()
            .is_empty()
    );

    // The exact spelling narrows.
    let hits = graph.search(&query("title:marker"), 20).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(fields(&hits[0]), ["title"]);
}

#[test]
fn search_an_invalid_pattern_is_a_value_error_naming_the_parse_error() {
    let error = SearchQuery::compile("(", SearchScope::All, SearchFilter::default()).unwrap_err();
    match &error {
        ValueError::InvalidPattern { pattern, reason } => {
            assert_eq!(pattern, "(");
            assert!(
                reason.contains("regex parse error"),
                "the engine's parse error is named: {reason}"
            );
        }
        other => panic!("expected InvalidPattern, got {other:?}"),
    }
    assert!(
        error.to_string().contains("invalid search pattern"),
        "{error}"
    );

    // The prefix is stripped before compilation, so the error names the
    // compiled part.
    let error =
        SearchQuery::compile("title:(", SearchScope::All, SearchFilter::default()).unwrap_err();
    assert!(matches!(
        error,
        ValueError::InvalidPattern { ref pattern, .. } if pattern == "("
    ));
}

#[test]
fn search_scopes_filters_and_orders_are_the_contract() {
    let mut graph = graph_with_epics(2);
    let wave = graph.add_wave(wave_draft("lane")).unwrap();

    let t1 = graph
        .add_task(
            TaskDraft {
                wave: Some(wave.id.clone()),
                ..draft(1, TaskKind::Task, Status::Open, "alpha one")
            },
            at(1),
        )
        .unwrap()
        .id;
    let t2 = graph
        .add_task(
            TaskDraft {
                evidence: Some("done".to_owned()),
                ..draft(1, TaskKind::Task, Status::Closed, "alpha two")
            },
            at(2),
        )
        .unwrap()
        .id;
    let t3 = graph
        .add_task(
            TaskDraft {
                wave: Some(wave.id.clone()),
                ..draft(2, TaskKind::Gate, Status::Open, "alpha three")
            },
            at(3),
        )
        .unwrap()
        .id;
    graph
        .add_task(draft(2, TaskKind::Task, Status::Open, "beta four"), at(4))
        .unwrap();

    let handover = |scope: HandoverScope| HandoverDraft {
        scope,
        workspace: "alpha workspace".to_owned(),
        landed: "alpha landed".to_owned(),
        next_step: "alpha next".to_owned(),
        blocked_on: "alpha blocked".to_owned(),
        unverified: "alpha unverified".to_owned(),
    };
    let h1 = graph
        .add_handover(handover(HandoverScope::Epic { id: epic_id(1) }), at(5))
        .unwrap()
        .id;
    let h2 = graph
        .add_handover(
            handover(HandoverScope::Wave {
                id: wave.id.clone(),
            }),
            at(6),
        )
        .unwrap()
        .id;
    let h3 = graph
        .add_handover(handover(HandoverScope::Epic { id: epic_id(2) }), at(7))
        .unwrap()
        .id;

    let search = |query: &str, scope: SearchScope, filter: SearchFilter| {
        let compiled = SearchQuery::compile(query, scope, filter).unwrap();
        graph.search(&compiled, 100).unwrap()
    };

    // The three scopes: tasks only, handovers only, and both with tasks
    // first. The task order is the canonical order restricted to hits.
    let all = search("alpha", SearchScope::All, SearchFilter::default());
    let canonical: Vec<String> = graph
        .canonical_order()
        .into_iter()
        .filter(|id| [&t1, &t2, &t3].contains(&id))
        .map(|id| id.to_string())
        .collect();
    let expected: Vec<String> = canonical
        .iter()
        .cloned()
        .chain([h1.to_string(), h3.to_string(), h2.to_string()])
        .collect();
    assert_eq!(ids(&all), expected);
    assert_eq!(all[0].kind, SearchHitKind::Task);
    assert_eq!(all.last().unwrap().kind, SearchHitKind::Handover);

    let tasks = search("alpha", SearchScope::Tasks, SearchFilter::default());
    assert_eq!(ids(&tasks), canonical);

    let handovers = search("alpha", SearchScope::Handovers, SearchFilter::default());
    assert_eq!(
        ids(&handovers),
        [h1.to_string(), h3.to_string(), h2.to_string()]
    );
    // The handover order is scope order, not creation order.
    assert_eq!(
        handovers[1].scope,
        Some(HandoverScope::Epic { id: epic_id(2) })
    );

    // status and kind narrow tasks only.
    let closed = search(
        "alpha",
        SearchScope::Tasks,
        SearchFilter {
            status: Some(Status::Closed),
            ..Default::default()
        },
    );
    assert_eq!(ids(&closed), [t2.to_string()]);
    let gates = search(
        "alpha",
        SearchScope::Tasks,
        SearchFilter {
            kind: Some(TaskKind::Gate),
            ..Default::default()
        },
    );
    assert_eq!(ids(&gates), [t3.to_string()]);
    let handovers_with_status = search(
        "alpha",
        SearchScope::Handovers,
        SearchFilter {
            status: Some(Status::Closed),
            kind: Some(TaskKind::Gate),
            ..Default::default()
        },
    );
    assert_eq!(
        ids(&handovers_with_status),
        [h1.to_string(), h3.to_string(), h2.to_string()],
        "status and kind leave handovers alone"
    );

    // epic and wave narrow tasks by membership and handovers by scope.
    let epic_one = search(
        "alpha",
        SearchScope::All,
        SearchFilter {
            epic: Some(epic_id(1)),
            ..Default::default()
        },
    );
    assert_eq!(
        ids(&epic_one),
        [t1.to_string(), t2.to_string(), h1.to_string()]
    );

    let wave_one = search(
        "alpha",
        SearchScope::All,
        SearchFilter {
            wave: Some(wave.id.clone()),
            ..Default::default()
        },
    );
    assert_eq!(
        ids(&wave_one),
        [t1.to_string(), t3.to_string(), h2.to_string()]
    );

    // Both filters AND on tasks; no handover scope can match both.
    let both = search(
        "alpha",
        SearchScope::All,
        SearchFilter {
            epic: Some(epic_id(1)),
            wave: Some(wave.id.clone()),
            ..Default::default()
        },
    );
    assert_eq!(ids(&both), [t1.to_string()]);

    // An epic scope uses the epic's induced canonical order, the
    // task_list derivation.
    let induced: Vec<String> = graph
        .canonical_order_of_epic(&epic_id(1))
        .unwrap()
        .into_iter()
        .filter(|id| [&t1, &t2].contains(&id))
        .map(|id| id.to_string())
        .collect();
    let epic_tasks = search(
        "alpha",
        SearchScope::Tasks,
        SearchFilter {
            epic: Some(epic_id(1)),
            ..Default::default()
        },
    );
    assert_eq!(ids(&epic_tasks), induced);

    // Unknown filter ids are unknown_id even when the half is empty.
    let unknown_epic = SearchQuery::compile(
        "alpha",
        SearchScope::Handovers,
        SearchFilter {
            epic: Some(epic_id(9)),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        graph.search(&unknown_epic, 10),
        Err(DomainError::UnknownId {
            id: epic_id(9).to_string()
        })
    );
    let unknown_wave = SearchQuery::compile(
        "alpha",
        SearchScope::Handovers,
        SearchFilter {
            wave: Some(wave_id(9)),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        graph.search(&unknown_wave, 10),
        Err(DomainError::UnknownId {
            id: wave_id(9).to_string()
        })
    );
}

#[test]
fn search_snippet_is_bounded_char_safe_and_from_the_first_field() {
    let mut graph = graph_with_epics(1);
    let long_body = format!("{}needle{}", "a".repeat(300), "b".repeat(300));
    graph
        .add_task(
            TaskDraft {
                body: long_body,
                ..draft(1, TaskKind::Task, Status::Open, "needle title")
            },
            at(1),
        )
        .unwrap();

    // The whole-body match would exceed the width; the title match is
    // first in canonical order, so it supplies the snippet.
    let hits = graph.search(&query("needle"), 20).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(fields(&hits[0]), ["title", "body"]);
    assert_eq!(hits[0].snippet, "needle title");

    let hits = graph.search(&query("body:needle"), 20).unwrap();
    let snippet = &hits[0].snippet;
    assert_eq!(snippet.chars().count(), SEARCH_SNIPPET_CHARS);
    assert!(snippet.starts_with('…'), "{snippet}");
    assert!(snippet.ends_with('…'), "{snippet}");
    assert!(snippet.contains("needle"), "{snippet}");

    // Char-safe: a multi-byte field is windowed by scalar values, not
    // bytes, and the markers are outside the content budget.
    let mut unicode = graph_with_epics(1);
    unicode
        .add_task(
            TaskDraft {
                body: format!("{}needle{}", "é".repeat(200), "è".repeat(200)),
                ..draft(1, TaskKind::Task, Status::Open, "unicode")
            },
            at(1),
        )
        .unwrap();
    let hits = unicode.search(&query("body:needle"), 20).unwrap();
    let snippet = &hits[0].snippet;
    assert_eq!(snippet.chars().count(), SEARCH_SNIPPET_CHARS);
    assert!(snippet.contains("needle"));
    assert_eq!(
        snippet.matches('é').count() + snippet.matches('è').count() + "needle".chars().count(),
        SEARCH_SNIPPET_CHARS - 2
    );

    let mut exact = graph_with_epics(1);
    let at_width = "x".repeat(SEARCH_SNIPPET_CHARS);
    exact
        .add_task(
            TaskDraft {
                body: at_width.clone(),
                ..draft(1, TaskKind::Task, Status::Open, "exact")
            },
            at(1),
        )
        .unwrap();
    let hits = exact.search(&query("body:xxxx"), 20).unwrap();
    assert_eq!(hits[0].snippet, at_width);
    assert!(!hits[0].snippet.contains('…'));

    // `ref` takes the first matching citation in canonical reference
    // order: tracker sorts before url, target before note.
    let mut refs = graph_with_epics(1);
    let mut references = References::new();
    references
        .insert(reference(
            ReferenceKind::Url,
            "https://marker.example",
            None,
        ))
        .unwrap();
    references
        .insert(reference(ReferenceKind::Tracker, "TRACKER-marker", None))
        .unwrap();
    refs.add_task(
        TaskDraft {
            references,
            ..draft(1, TaskKind::Task, Status::Open, "references")
        },
        at(1),
    )
    .unwrap();
    let hits = refs.search(&query("ref:marker"), 20).unwrap();
    assert_eq!(hits[0].snippet, "TRACKER-marker");
    assert_eq!(fields(&hits[0]), ["ref"]);
}

#[test]
fn search_limit_zero_and_the_cap() {
    let graph = graph_with_tasks(1, 205);
    let query = query("");
    assert!(graph.search(&query, 0).unwrap().is_empty());
    assert_eq!(SEARCH_LIMIT_CAP, 200);
    for limit in [200, 201, 1_000] {
        assert_eq!(
            graph.search(&query, limit).unwrap().len(),
            usize::try_from(SEARCH_LIMIT_CAP).unwrap(),
            "limit {limit} is silently capped"
        );
    }
    assert_eq!(graph.search(&query, 1).unwrap().len(), 1);
    assert_eq!(graph.search(&query, 17).unwrap().len(), 17);
}

#[test]
fn search_is_deterministic_and_case_sensitive_by_default() {
    let mut graph = graph_with_epics(1);
    let task_id = all_fields_task(&mut graph);
    handover_with_all_fields(&mut graph, HandoverScope::Epic { id: epic_id(1) });

    let compiled = query("marker");
    let first = graph.search(&compiled, 20).unwrap();
    let second = graph.search(&compiled, 20).unwrap();
    assert_eq!(first, second);
    assert_eq!(first[0].id, task_id.to_string());
    assert_eq!(first.len(), 2, "one task, one handover");

    // Case-sensitive by default; the inline flag widens it.
    assert!(graph.search(&query("MARKER"), 20).unwrap().is_empty());
    assert_eq!(graph.search(&query("(?i)MARKER"), 20).unwrap(), first);
}

#[test]
fn search_scope_defaults_to_all() {
    assert_eq!(SearchScope::default(), SearchScope::All);
}

#[test]
fn search_an_explicit_id_field_uses_the_canonical_spelling() {
    let mut graph = graph_with_epics(1);
    let task_id = all_fields_task(&mut graph);
    let pattern = format!("id:^{}$", task_id);
    let hits = graph.search(&query(&pattern), 20).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, task_id.to_string());
    assert_eq!(fields(&hits[0]), ["id"]);
}

/// `search` is the domain's own query: the handover half alone is a
/// filtered, reordered view of [`Graph::handovers`], never a new state.
#[test]
fn search_reads_the_graph_state_it_reports() {
    let mut graph = graph_with_epics(2);
    let h = graph
        .add_handover(
            handover_draft(HandoverScope::Epic { id: epic_id(2) }),
            at(1),
        )
        .unwrap();
    let hits = graph
        .search(
            &SearchQuery::compile(
                "the next slice",
                SearchScope::Handovers,
                SearchFilter::default(),
            )
            .unwrap(),
            10,
        )
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, h.id.to_string());
    assert_eq!(hits[0].scope, Some(HandoverScope::Epic { id: epic_id(2) }));
    assert_eq!(hits[0].snippet, "the next slice");
}
