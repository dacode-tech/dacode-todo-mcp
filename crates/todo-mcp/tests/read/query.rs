//! The query cluster's suite (t34): the five read tools through the
//! protocol — request bytes in, response bytes out, never by calling
//! the handler around it (§10) — with one golden per tool holding the
//! tool's full JSON-RPC response lines in the request order each
//! builder below documents. The goldens pin the bytes; the domain
//! agreement test pins the semantics against the domain's own answers
//! computed in-process over the same fixture, so a wire shape that is
//! deterministic but wrong cannot pass; the determinism test sends the
//! same request twice and compares bytes (§8).

use std::str::FromStr;

use serde_json::{Value, json};
use todo_domain::{RepoSlug, StatusCounts};
use todo_store::{DataRoot, Store};

use crate::common::{assert_carrier, assert_golden, call, drive, fixture, structured};

// =================================================================
// The request builders — each documents the request order its tool's
// golden pins: the success responses first, then the error responses
// (an unknown repo, an unknown epic/task/decision, a malformed id or
// slug, and — for `next_task`, the representative — an unknown
// argument field, rmcp's own codeless argument fault).
// =================================================================

/// `next_task`'s request order: the repo scope, the two epic scopes,
/// the wave scope alone and with an epic (AND), an unknown repo, an
/// unknown epic, an unknown/cross-repo wave, malformed ids and slug,
/// an unknown argument field.
fn next_task_requests() -> Vec<String> {
    vec![
        call(2, "next_task", r#"{"repo":"fixture"}"#),
        call(3, "next_task", r#"{"repo":"fixture","epic":"fixture:E1"}"#),
        call(4, "next_task", r#"{"repo":"fixture","epic":"fixture:E2"}"#),
        call(5, "next_task", r#"{"repo":"fixture","wave":"fixture:W1"}"#),
        call(
            6,
            "next_task",
            r#"{"repo":"fixture","epic":"fixture:E1","wave":"fixture:W1"}"#,
        ),
        call(7, "next_task", r#"{"repo":"nosuch"}"#),
        call(8, "next_task", r#"{"repo":"fixture","epic":"fixture:E9"}"#),
        call(9, "next_task", r#"{"repo":"fixture","wave":"fixture:W9"}"#),
        call(10, "next_task", r#"{"repo":"fixture","wave":"alpha:W1"}"#),
        call(11, "next_task", r#"{"repo":"fixture","epic":"fixture:U1"}"#),
        call(12, "next_task", r#"{"repo":"fixture","wave":"fixture:E1"}"#),
        call(13, "next_task", r#"{"repo":"Bad!"}"#),
        call(14, "next_task", r#"{"repo":"fixture","epik":"fixture:E1"}"#),
    ]
}

/// `next_items`'s request order: the repo scope at the default limit
/// and an explicit one, the epic scope both ways, the task scope both
/// ways, the wave scope alone and with an epic (AND), the
/// contradictory scopes (epic+task, wave+task), an unknown repo, an
/// unknown epic, an unknown task, unknown and malformed wave ids, a
/// malformed task id, a malformed slug.
fn next_items_requests() -> Vec<String> {
    vec![
        call(2, "next_items", r#"{"repo":"fixture"}"#),
        call(3, "next_items", r#"{"repo":"fixture","limit":2}"#),
        call(4, "next_items", r#"{"repo":"fixture","epic":"fixture:E2"}"#),
        call(
            5,
            "next_items",
            r#"{"repo":"fixture","epic":"fixture:E2","limit":3}"#,
        ),
        call(6, "next_items", r#"{"repo":"fixture","task":"fixture:U1"}"#),
        call(
            7,
            "next_items",
            r#"{"repo":"fixture","task":"fixture:U1","limit":1}"#,
        ),
        call(
            8,
            "next_items",
            r#"{"repo":"fixture","epic":"fixture:E1","task":"fixture:U1"}"#,
        ),
        call(9, "next_items", r#"{"repo":"fixture","wave":"fixture:W1"}"#),
        call(
            10,
            "next_items",
            r#"{"repo":"fixture","epic":"fixture:E2","wave":"fixture:W1"}"#,
        ),
        call(11, "next_items", r#"{"repo":"nosuch"}"#),
        call(
            12,
            "next_items",
            r#"{"repo":"fixture","epic":"fixture:E9"}"#,
        ),
        call(
            13,
            "next_items",
            r#"{"repo":"fixture","task":"fixture:U99"}"#,
        ),
        call(
            14,
            "next_items",
            r#"{"repo":"fixture","wave":"fixture:W9"}"#,
        ),
        call(
            15,
            "next_items",
            r#"{"repo":"fixture","wave":"fixture:W1","task":"fixture:U1"}"#,
        ),
        call(16, "next_items", r#"{"repo":"fixture","wave":"alpha:W1"}"#),
        call(
            17,
            "next_items",
            r#"{"repo":"fixture","task":"fixture:E1"}"#,
        ),
        call(
            18,
            "next_items",
            r#"{"repo":"fixture","wave":"fixture:E1"}"#,
        ),
        call(19, "next_items", r#"{"repo":"Bad!"}"#),
    ]
}

/// `status_summary`'s request order: the repo scope, the two epic
/// scopes, the wave scope alone and with an epic (AND), an unknown
/// repo, an unknown epic, an unknown/cross-repo wave, malformed ids
/// and slug.
fn status_summary_requests() -> Vec<String> {
    vec![
        call(2, "status_summary", r#"{"repo":"fixture"}"#),
        call(
            3,
            "status_summary",
            r#"{"repo":"fixture","epic":"fixture:E1"}"#,
        ),
        call(
            4,
            "status_summary",
            r#"{"repo":"fixture","epic":"fixture:E2"}"#,
        ),
        call(
            5,
            "status_summary",
            r#"{"repo":"fixture","wave":"fixture:W1"}"#,
        ),
        call(
            6,
            "status_summary",
            r#"{"repo":"fixture","epic":"fixture:E1","wave":"fixture:W1"}"#,
        ),
        call(7, "status_summary", r#"{"repo":"nosuch"}"#),
        call(
            8,
            "status_summary",
            r#"{"repo":"fixture","epic":"fixture:E9"}"#,
        ),
        call(
            9,
            "status_summary",
            r#"{"repo":"fixture","wave":"fixture:W9"}"#,
        ),
        call(
            10,
            "status_summary",
            r#"{"repo":"fixture","wave":"alpha:W1"}"#,
        ),
        call(
            11,
            "status_summary",
            r#"{"repo":"fixture","epic":"fixture:U1"}"#,
        ),
        call(
            12,
            "status_summary",
            r#"{"repo":"fixture","wave":"fixture:E1"}"#,
        ),
        call(13, "status_summary", r#"{"repo":"Bad!"}"#),
    ]
}

/// `task_show`'s request order: the rich task (references, priority,
/// until), the gate-kind task, an unknown repo, an unknown task, a
/// malformed task id, a malformed slug.
fn task_show_requests() -> Vec<String> {
    vec![
        call(2, "task_show", r#"{"repo":"fixture","task":"fixture:U1"}"#),
        call(3, "task_show", r#"{"repo":"fixture","task":"fixture:U2"}"#),
        call(4, "task_show", r#"{"repo":"nosuch","task":"fixture:U1"}"#),
        call(5, "task_show", r#"{"repo":"fixture","task":"fixture:U99"}"#),
        call(6, "task_show", r#"{"repo":"fixture","task":"fixture:D1"}"#),
        call(7, "task_show", r#"{"repo":"Bad!","task":"fixture:U1"}"#),
    ]
}

/// `decision_show`'s request order: the signed decision (resolution,
/// references), the open one, an unknown repo, an unknown decision, a
/// malformed decision id, a malformed slug.
fn decision_show_requests() -> Vec<String> {
    vec![
        call(
            2,
            "decision_show",
            r#"{"repo":"fixture","decision":"fixture:D3"}"#,
        ),
        call(
            3,
            "decision_show",
            r#"{"repo":"fixture","decision":"fixture:D1"}"#,
        ),
        call(
            4,
            "decision_show",
            r#"{"repo":"nosuch","decision":"fixture:D1"}"#,
        ),
        call(
            5,
            "decision_show",
            r#"{"repo":"fixture","decision":"fixture:D9"}"#,
        ),
        call(
            6,
            "decision_show",
            r#"{"repo":"fixture","decision":"fixture:U1"}"#,
        ),
        call(
            7,
            "decision_show",
            r#"{"repo":"Bad!","decision":"fixture:D1"}"#,
        ),
    ]
}

// =================================================================
// The golden suite
// =================================================================

/// Drives the fixture and asserts the responses against the golden,
/// after checking the session ended cleanly.
fn assert_tool_golden(requests: &[String], name: &str) {
    let root = fixture();
    let driven = drive(root.path(), requests);
    assert!(
        driven.status.success(),
        "a completed handshake ends 0; stderr: {}",
        driven.stderr
    );
    assert_golden(name, driven.responses.concat().as_bytes());
}

/// `next_task`'s request→response bytes, pinned: the repo scope,
/// the two epic scopes, and the error shapes.
#[test]
fn next_task_matches_its_golden() {
    assert_tool_golden(&next_task_requests(), "next_task.v1");
}

/// `next_items`'s request→response bytes, pinned: the three
/// scopes at the default and explicit limits, the contradictory
/// scopes, and the error shapes.
#[test]
fn next_items_matches_its_golden() {
    assert_tool_golden(&next_items_requests(), "next_items.v1");
}

/// `status_summary`'s request→response bytes, pinned: the repo
/// scope, the two epic scopes, and the error shapes.
#[test]
fn status_summary_matches_its_golden() {
    assert_tool_golden(&status_summary_requests(), "status_summary.v1");
}

/// `task_show`'s request→response bytes, pinned: the rich task,
/// the gate-kind task, and the error shapes.
#[test]
fn task_show_matches_its_golden() {
    assert_tool_golden(&task_show_requests(), "task_show.v1");
}

/// `decision_show`'s request→response bytes, pinned: the signed
/// decision, the open one, and the error shapes.
#[test]
fn decision_show_matches_its_golden() {
    assert_tool_golden(&decision_show_requests(), "decision_show.v1");
}

// =================================================================
// tools/list — the advertised schemas
// =================================================================

/// `tools/list` advertises every landed tool with a declared
/// outputSchema (D15: every tool declares one explicitly) and no
/// description anywhere — the tool's, a property's, a schema's, a
/// variant's — carries a line break: the doc comments become the
/// schema descriptions verbatim, so a multi-line doc would put its
/// line breaks into the wire bytes. The goldens hold `tools/call`
/// responses, so this is where the schema discipline is pinned.
#[test]
fn tools_list_advertises_output_schemas_with_single_line_descriptions() {
    let root = fixture();
    let request = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#.to_owned();
    let driven = drive(root.path(), &[request]);
    assert!(
        driven.status.success(),
        "a completed handshake ends 0; stderr: {}",
        driven.stderr
    );
    let value: Value = serde_json::from_str(&driven.responses[0]).expect("tools/list answers JSON");
    let tools = value["result"]["tools"].as_array().expect("the tool list");
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().expect("a tool name"))
        .collect();
    assert_eq!(
        names,
        [
            "decision_add",
            "decision_list",
            "decision_show",
            "decision_update",
            "doc_list",
            "doc_register",
            "doc_set_path",
            "doc_update",
            "epic_add",
            "epic_list",
            "epic_update",
            "graph_show",
            "handover_add",
            "handover_list",
            "handover_show",
            "import_md",
            "next_items",
            "next_task",
            "repo_list",
            "repo_register",
            "repo_set_path",
            "repo_show",
            "reward_reflect",
            "search",
            "status_summary",
            "task_add",
            "task_link",
            "task_list",
            "task_show",
            "task_unlink",
            "task_update",
            "wave_add",
            "wave_list",
            "wave_update"
        ],
        "all thirty-four landed tools, sorted by name"
    );
    for tool in tools {
        assert!(
            tool.get("outputSchema")
                .is_some_and(|schema| !schema.is_null()),
            "{} advertises an outputSchema",
            tool["name"]
        );
    }
    assert_no_newline_in_descriptions(&value, "$");
}

/// `tools/list` advertises no integer-family `format` hint in any
/// schema — input or output, at any depth (`$defs` included): schemars
/// emits OpenAPI integer formats JSON Schema validators do not know,
/// and a strict-mode client could reject the schemas outright (board
/// U32, resolved 2026-10-07). The walk covers every advertised schema,
/// so a future `u64` field that bypasses the `schema` module's two
/// seams fails here — the class is closed by this pin, not by the call
/// sites. The family list below is this test's own copy, the
/// independent-oracle pattern, not a constant shared with production.
#[test]
fn tools_list_advertises_no_integer_format_hints() {
    let root = fixture();
    let request = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#.to_owned();
    let driven = drive(root.path(), &[request]);
    assert!(
        driven.status.success(),
        "a completed handshake ends 0; stderr: {}",
        driven.stderr
    );
    let value: Value = serde_json::from_str(&driven.responses[0]).expect("tools/list answers JSON");
    let tools = value["result"]["tools"].as_array().expect("the tool list");
    let mut offenders: Vec<String> = Vec::new();
    for tool in tools {
        let name = tool["name"].as_str().expect("a tool name");
        for side in ["inputSchema", "outputSchema"] {
            if let Some(schema) = tool.get(side) {
                collect_integer_formats(schema, &format!("{name}.{side}"), &mut offenders);
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "integer-family format hints survived the strip: {offenders:?}"
    );
}

/// `next_items`'s `limit` keeps its nullable-integer shape —
/// `["integer", "null"]` with `minimum: 0` — through the `schema_with`
/// customization that strips its format hint: the customization
/// delegates to schemars' own `Option<u64>` spelling, and this pin
/// holds that delegation honest (a bare `u64` schema would drop the
/// null arm and silently make `limit: null` invalid).
#[test]
fn next_items_limit_keeps_its_nullable_integer_shape() {
    let root = fixture();
    let request = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#.to_owned();
    let driven = drive(root.path(), &[request]);
    assert!(
        driven.status.success(),
        "a completed handshake ends 0; stderr: {}",
        driven.stderr
    );
    let value: Value = serde_json::from_str(&driven.responses[0]).expect("tools/list answers JSON");
    let tools = value["result"]["tools"].as_array().expect("the tool list");
    let next_items = tools
        .iter()
        .find(|tool| tool["name"] == "next_items")
        .expect("next_items is advertised");
    let limit = &next_items["inputSchema"]["properties"]["limit"];
    let types = limit["type"].as_array().expect("limit's type is an array");
    let spellings: Vec<&str> = types
        .iter()
        .map(|kind| kind.as_str().expect("a type spelling"))
        .collect();
    assert_eq!(spellings, ["integer", "null"]);
    assert_eq!(limit["minimum"], json!(0));
    assert!(
        limit.get("format").is_none(),
        "limit carries a format hint: {:?}",
        limit["format"]
    );
}

/// The optional `limit` fields stay optional in the advertised schemas:
/// `next_items` and `search` both take an absent `limit` (defaults 10 and
/// 20), so a schema-validating client must be able to omit it. The
/// `schema_with` customization must not smuggle the field into
/// `required`; `search`'s only required parameter is `query`.
#[test]
fn limit_stays_optional_in_the_advertised_schemas() {
    let root = fixture();
    let request = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#.to_owned();
    let driven = drive(root.path(), &[request]);
    assert!(
        driven.status.success(),
        "a completed handshake ends 0; stderr: {}",
        driven.stderr
    );
    let value: Value = serde_json::from_str(&driven.responses[0]).expect("tools/list answers JSON");
    let tools = value["result"]["tools"].as_array().expect("the tool list");
    let required_of = |name: &str| -> Vec<String> {
        let tool = tools
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("{name} is advertised"));
        tool["inputSchema"]["required"]
            .as_array()
            .map(|required| {
                required
                    .iter()
                    .filter_map(|key| key.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    for name in ["next_items", "search"] {
        let required = required_of(name);
        assert!(
            !required.iter().any(|key| key == "limit"),
            "{name} marks limit required: {required:?}"
        );
    }
    assert_eq!(required_of("search"), vec!["query".to_owned()]);
}

/// The walk behind the no-format pin: collects every `"format"` key
/// carrying an integer-family value, with its path, so a failure names
/// the offender instead of counting.
fn collect_integer_formats(value: &Value, path: &str, offenders: &mut Vec<String>) {
    const INTEGER_FORMATS: [&str; 12] = [
        "int8", "int16", "int32", "int64", "int128", "int", "uint8", "uint16", "uint32", "uint64",
        "uint128", "uint",
    ];
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                if key == "format"
                    && let Some(format) = inner.as_str()
                    && INTEGER_FORMATS.contains(&format)
                {
                    offenders.push(format!("{path} (format {format})"));
                }
                collect_integer_formats(inner, &format!("{path}.{key}"), offenders);
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                collect_integer_formats(item, &format!("{path}[{index}]"), offenders);
            }
        }
        _ => {}
    }
}

/// `tools/list` advertises every enum field in the flat idiom (t88,
/// the f120/f121 class's generation-side lever): the values inline,
/// quoted, in the enum's declaration order — `{"type": "string",
/// "enum": […]}` directly on a non-nullable field, the flattened arm
/// plus the null arm inside the kept `anyOf` wrapper on a nullable
/// one — never schemars' oneOf-of-consts indirection, and never a
/// type-array with `null` inside the values. Struct definitions stay
/// `$ref`s: the failure evidence is enum-specific. The walk covers
/// every advertised schema on both sides, so an enum type that misses
/// the inline mark or a shape the flatten does not recognize fails
/// here — the class is closed by this pin, not by the call sites.
#[test]
fn tools_list_advertises_enum_values_in_the_flat_idiom() {
    let root = fixture();
    let request = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#.to_owned();
    let driven = drive(root.path(), &[request]);
    assert!(
        driven.status.success(),
        "a completed handshake ends 0; stderr: {}",
        driven.stderr
    );
    let value: Value = serde_json::from_str(&driven.responses[0]).expect("tools/list answers JSON");
    let tools = value["result"]["tools"].as_array().expect("the tool list");
    let mut offenders: Vec<String> = Vec::new();
    for tool in tools {
        let name = tool["name"].as_str().expect("a tool name");
        for side in ["inputSchema", "outputSchema"] {
            if let Some(schema) = tool.get(side) {
                let defs = schema.get("$defs").cloned().unwrap_or(Value::Null);
                collect_flat_enum_offenses(
                    schema,
                    &defs,
                    &format!("{name}.{side}"),
                    &mut offenders,
                );
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "schemas off the flat enum idiom: {offenders:?}"
    );
    let by_name = |name: &str| {
        tools
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap_or_else(|| panic!("{name} is advertised"))
    };
    // The spot pins: the three vocabularies an agent picks by, the
    // values exactly and in declaration order — the nullable fields
    // through the kept anyOf wrapper's flattened arm with the null
    // arm beside it, the non-nullable kind directly.
    let status = &by_name("task_update")["inputSchema"]["properties"]["status"];
    assert_eq!(
        status["anyOf"][0]["enum"],
        json!([
            "open", "in_work", "blocked", "deferred", "closed", "wontfix"
        ])
    );
    assert_eq!(status["anyOf"][1], json!({ "type": "null" }));
    let priority = &by_name("task_add")["inputSchema"]["properties"]["priority"];
    assert_eq!(
        priority["anyOf"][0]["enum"],
        json!(["high", "medium", "low"])
    );
    assert_eq!(priority["anyOf"][1], json!({ "type": "null" }));
    assert_eq!(
        by_name("task_add")["inputSchema"]["properties"]["kind"]["enum"],
        json!(["task", "gate", "finding", "debt"])
    );
    // ReferenceParam survives as a `$ref`: the struct definitions are
    // untouched by the flatten.
    let references = &by_name("task_add")["inputSchema"]["properties"]["references"];
    assert_eq!(
        references["items"],
        json!({ "$ref": "#/$defs/ReferenceParam" })
    );
    assert_eq!(
        by_name("task_add")["inputSchema"]["$defs"]["ReferenceParam"]["type"],
        json!("object")
    );
}

/// Every advertised output schema is the error union (U51): `anyOf` of
/// the success arm and D15's carrier, with `$schema`/`title`/`$defs`
/// hoisted to the union's root — a strict client validating any
/// response against the declaration, error results included, accepts
/// both arms instead of masking a tool failure as an opaque schema
/// mismatch. The carrier arm is asserted exactly; the success arm's
/// contents are the flat-enum walk's and the protocol pin's business.
#[test]
fn every_advertised_output_schema_is_the_error_union() {
    let root = fixture();
    let request = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#.to_owned();
    let driven = drive(root.path(), &[request]);
    assert!(
        driven.status.success(),
        "a completed handshake ends 0; stderr: {}",
        driven.stderr
    );
    let value: Value = serde_json::from_str(&driven.responses[0]).expect("tools/list answers JSON");
    let tools = value["result"]["tools"].as_array().expect("the tool list");
    for tool in tools {
        let name = tool["name"].as_str().expect("a tool name");
        let schema = tool
            .get("outputSchema")
            .unwrap_or_else(|| panic!("{name} advertises an outputSchema"));
        let arms = schema["anyOf"]
            .as_array()
            .unwrap_or_else(|| panic!("{name}.outputSchema is the anyOf union"));
        assert_eq!(arms.len(), 2, "{name}.outputSchema.anyOf");
        assert_eq!(
            arms[1],
            json!({
                "description": "D15's error carrier: the §6.1 code a client branches on and its message — the shape every tool failure answers.",
                "type": "object",
                "properties": {
                    "code": {
                        "description": "The §6.1 code a client branches on.",
                        "type": "string"
                    },
                    "message": {
                        "description": "The failure's message — the remedy text.",
                        "type": "string"
                    }
                },
                "required": ["code", "message"]
            }),
            "{name}.outputSchema.anyOf[1]"
        );
        // The document-level keys sit at the union's root, never
        // inside an arm: a `$defs` behind `anyOf[0]` would strand every
        // `$ref` the arms carry.
        assert_eq!(arms[0]["type"], json!("object"), "{name}'s success arm");
        let success = arms[0].as_object().unwrap();
        assert!(!success.contains_key("$defs"), "{name}'s arm carries $defs");
        assert!(
            !success.contains_key("$schema"),
            "{name}'s arm carries $schema"
        );
    }
}

/// A failing call's carrier satisfies the advertised error arm (U51):
/// the response a strict client validates against the declaration is
/// the arm the declaration promises. Both the advertisement and the
/// failure are driven over the wire — the satisfaction check is by
/// construction: every required key present with the declared type,
/// every present key a declared property of that type.
#[test]
fn a_failing_call_satisfies_the_advertised_error_arm() {
    let root = fixture();
    let requests = vec![
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#.to_owned(),
        call(
            3,
            "task_show",
            r#"{"repo":"fixture","task":"fixture:U999"}"#,
        ),
    ];
    let driven = drive(root.path(), &requests);
    assert!(
        driven.status.success(),
        "a completed handshake ends 0; stderr: {}",
        driven.stderr
    );
    let tools: Value = serde_json::from_str(&driven.responses[0]).expect("tools/list answers JSON");
    let schema = &tools["result"]["tools"]
        .as_array()
        .expect("the tool list")
        .iter()
        .find(|tool| tool["name"] == "task_show")
        .expect("task_show is advertised")["outputSchema"];
    let arm = &schema["anyOf"][1];
    let answer = structured(&driven.responses[1]);
    assert_eq!(answer["code"], json!("unknown_id"));
    for key in arm["required"].as_array().expect("the arm's required") {
        let key = key.as_str().expect("a required key");
        assert!(
            answer.get(key).is_some_and(Value::is_string),
            "the carrier's {key} is a present string"
        );
    }
    for (key, value) in answer.as_object().expect("the carrier") {
        assert_eq!(
            arm["properties"][key]["type"],
            json!("string"),
            "the carrier's {key} is a declared string property"
        );
        assert!(value.is_string(), "the carrier's {key} is a string");
    }
}

/// The walk behind the flat-enum pin: collects every offense against
/// the flat idiom, with its path, so a failure names the offender
/// instead of counting — a oneOf-of-consts anywhere (inline or behind
/// a `$ref`), a `$ref` that resolves to nothing, and an `enum` that
/// is not a non-empty array of strings. The const-arm recognizer
/// below is this test's own copy, the independent-oracle pattern, not
/// a constant shared with production.
fn collect_flat_enum_offenses(
    value: &Value,
    defs: &Value,
    path: &str,
    offenders: &mut Vec<String>,
) {
    let Value::Object(map) = value else {
        // Arrays are walked item-by-item: the error union puts every
        // success schema behind `anyOf[0]`, and a walk that stopped at
        // arrays would go vacuous over exactly the schemas the union
        // wraps.
        if let Value::Array(items) = value {
            for (index, item) in items.iter().enumerate() {
                collect_flat_enum_offenses(item, defs, &format!("{path}[{index}]"), offenders);
            }
        }
        return;
    };
    if let Some(Value::Array(arms)) = map.get("oneOf")
        && !arms.is_empty()
        && arms.iter().all(is_string_const_arm)
    {
        offenders.push(format!("{path} (a oneOf-of-consts survived the flatten)"));
    }
    if let Some(reference) = map.get("$ref").and_then(Value::as_str) {
        match reference
            .strip_prefix("#/$defs/")
            .and_then(|name| defs.get(name))
        {
            Some(target) => {
                if let Some(Value::Array(arms)) = target.get("oneOf")
                    && !arms.is_empty()
                    && arms.iter().all(is_string_const_arm)
                {
                    offenders.push(format!(
                        "{path} ($ref {reference} resolves to a oneOf-of-consts)"
                    ));
                }
            }
            None => offenders.push(format!(
                "{path} (a $ref that resolves to nothing: {reference})"
            )),
        }
    }
    if let Some(enum_value) = map.get("enum") {
        let well_formed = match enum_value {
            Value::Array(values) => !values.is_empty() && values.iter().all(Value::is_string),
            _ => false,
        };
        if !well_formed {
            offenders.push(format!(
                "{path} (an enum that is not a non-empty array of strings)"
            ));
        }
    }
    for (key, inner) in map {
        collect_flat_enum_offenses(inner, defs, &format!("{path}.{key}"), offenders);
    }
}

/// Whether one `oneOf` arm is schemars' const spelling of a string
/// enum variant: a string `const` with at most a `description` beside
/// it.
fn is_string_const_arm(arm: &Value) -> bool {
    let Value::Object(map) = arm else {
        return false;
    };
    map.get("type").and_then(Value::as_str) == Some("string")
        && map.get("const").is_some_and(Value::is_string)
        && map
            .keys()
            .all(|key| key == "description" || key == "type" || key == "const")
}

/// The walk's own semantics, pinned on synthetic schemas: a non-array
/// `enum` value, an empty array and a non-string member are offenses;
/// a well-formed enum stays silent. The real flatten only produces
/// non-empty string arrays, so these shapes never surface through the
/// live schemas — the walk is the only line of defense for its own
/// clause, and this pin holds it to the clause's letter.
#[test]
fn the_flat_enum_walk_pins_its_own_clause() {
    let defs = Value::Null;
    for (schema, label) in [
        (json!({ "enum": "open" }), "a non-array enum value"),
        (json!({ "enum": [] }), "an empty enum array"),
        (json!({ "enum": [1, "two"] }), "a non-string enum member"),
    ] {
        let mut offenders = Vec::new();
        collect_flat_enum_offenses(&schema, &defs, "synthetic", &mut offenders);
        assert_eq!(
            offenders,
            vec!["synthetic (an enum that is not a non-empty array of strings)".to_owned()],
            "{label}"
        );
    }
    let mut offenders = Vec::new();
    collect_flat_enum_offenses(
        &json!({ "enum": ["open", "closed"] }),
        &defs,
        "synthetic",
        &mut offenders,
    );
    assert!(offenders.is_empty(), "a well-formed enum offends nothing");
}

/// The walk descends into arrays: a oneOf-of-consts nested inside an
/// `anyOf` arm — the pre-flatten nullable-enum shape, and the shape
/// the error union puts every success schema behind — is an offense,
/// not a shape the walk walks around. Red-first against the walk that
/// stopped at arrays.
#[test]
fn the_flat_enum_walk_descends_into_arrays() {
    let schema = json!({
        "anyOf": [
            {
                "oneOf": [
                    { "type": "string", "const": "open" },
                    { "type": "string", "const": "closed" }
                ]
            },
            { "type": "null" }
        ]
    });
    let mut offenders = Vec::new();
    collect_flat_enum_offenses(&schema, &Value::Null, "synthetic", &mut offenders);
    assert_eq!(
        offenders,
        vec!["synthetic.anyOf[0] (a oneOf-of-consts survived the flatten)".to_owned()]
    );
}

// =================================================================
// The unknown-id codes via the carrier
// =================================================================

/// Unknown repos, epics, tasks and decisions carry `unknown_id` via
/// D15's carrier: `isError: true`, `structuredContent.code`, the same
/// JSON mirrored into the text block.
#[test]
fn unknown_ids_carry_their_codes_via_the_carrier() {
    let root = fixture();
    let driven = drive(
        root.path(),
        &[
            call(2, "next_task", r#"{"repo":"nosuch"}"#),
            call(3, "next_items", r#"{"repo":"nosuch"}"#),
            call(4, "status_summary", r#"{"repo":"nosuch"}"#),
            call(5, "task_show", r#"{"repo":"nosuch","task":"fixture:U1"}"#),
            call(
                6,
                "decision_show",
                r#"{"repo":"nosuch","decision":"fixture:D1"}"#,
            ),
            call(7, "next_task", r#"{"repo":"fixture","epic":"fixture:E9"}"#),
            call(8, "next_items", r#"{"repo":"fixture","epic":"fixture:E9"}"#),
            call(
                9,
                "status_summary",
                r#"{"repo":"fixture","epic":"fixture:E9"}"#,
            ),
            call(
                10,
                "task_show",
                r#"{"repo":"fixture","task":"fixture:U99"}"#,
            ),
            call(
                11,
                "decision_show",
                r#"{"repo":"fixture","decision":"fixture:D9"}"#,
            ),
            call(12, "next_task", r#"{"repo":"fixture","wave":"fixture:W9"}"#),
            call(13, "next_items", r#"{"repo":"fixture","wave":"alpha:W1"}"#),
            call(
                14,
                "status_summary",
                r#"{"repo":"fixture","wave":"fixture:W9"}"#,
            ),
        ],
    );
    let expected = [
        "unknown id: nosuch",
        "unknown id: nosuch",
        "unknown id: nosuch",
        "unknown id: nosuch",
        "unknown id: nosuch",
        "unknown id: fixture:E9",
        "unknown id: fixture:E9",
        "unknown id: fixture:E9",
        "unknown id: fixture:U99",
        "unknown id: fixture:D9",
        "unknown id: fixture:W9",
        "unknown id: alpha:W1",
        "unknown id: fixture:W9",
    ];
    for (response, message) in driven.responses.iter().zip(expected) {
        assert_carrier(response, "unknown_id", message);
    }
}

// =================================================================
// Malformed ids and slugs
// =================================================================

/// Malformed slugs and ids carry `invalid` (U9's mapping of the
/// domain's `ValueError`) — and a malformed id outranks an unknown
/// repo: the parse happens before the store is touched, so the last
/// call answers `invalid`, not `unknown_id`.
#[test]
fn malformed_ids_and_slugs_carry_invalid_before_the_store_is_touched() {
    let root = fixture();
    let driven = drive(
        root.path(),
        &[
            call(2, "next_task", r#"{"repo":"Bad!"}"#),
            call(3, "next_task", r#"{"repo":"fixture","epic":"fixture:U1"}"#),
            call(4, "next_items", r#"{"repo":"fixture","task":"fixture:E1"}"#),
            call(5, "task_show", r#"{"repo":"fixture","task":"fixture:D1"}"#),
            call(
                6,
                "decision_show",
                r#"{"repo":"fixture","decision":"fixture:U1"}"#,
            ),
            call(7, "next_task", r#"{"repo":"nosuch","epic":"bad"}"#),
            call(
                8,
                "next_items",
                r#"{"repo":"fixture","wave":"fixture:W1","task":"fixture:U1"}"#,
            ),
        ],
    );
    let expected = [
        "invalid repository slug: \"Bad!\"",
        "invalid node id: \"fixture:U1\"",
        "invalid node id: \"fixture:E1\"",
        "invalid node id: \"fixture:D1\"",
        "invalid node id: \"fixture:U1\"",
        "invalid node id: \"bad\"",
        "wave and task are mutually exclusive scopes",
    ];
    for (response, message) in driven.responses.iter().zip(expected) {
        assert_carrier(response, "invalid", message);
    }
}

// =================================================================
// The unknown argument field
// =================================================================

/// An unknown argument field is rmcp's own argument fault — tool-level
/// `isError`, unstructured text, no code — because
/// `deny_unknown_fields` turned the silent drop into a rejection
/// before the tool body ran. One representative tool; the mechanism is
/// identical per params struct.
#[test]
fn an_unknown_argument_field_is_rejected_before_the_tool_body() {
    let root = fixture();
    let driven = drive(
        root.path(),
        &[call(
            2,
            "next_task",
            r#"{"repo":"fixture","epik":"fixture:E1"}"#,
        )],
    );
    let response = &driven.responses[0];
    let value: Value = serde_json::from_str(response).expect("the response line is JSON");
    assert_eq!(value["result"]["isError"], json!(true), "{response}");
    assert!(
        value["result"].get("structuredContent").is_none(),
        "an argument fault carries no code: {response}"
    );
    let text = value["result"]["content"][0]["text"]
        .as_str()
        .expect("the fault text");
    assert!(
        text.contains("failed to deserialize parameters"),
        "{response}"
    );
    assert!(text.contains("unknown field `epik`"), "{response}");
}

// =================================================================
// The domain agreement
// =================================================================

/// The wire agrees with the domain, field-for-field, over the same
/// fixture: the domain's answers computed in-process (after the drive —
/// the advisory lock is per process) against the parsed wire
/// responses. The golden pins the bytes; this pins the semantics, so a
/// wire shape that is deterministic but wrong cannot pass.
#[test]
fn the_wire_agrees_with_the_domain_over_the_same_fixture() {
    let root = fixture();
    let driven = drive(
        root.path(),
        &[
            call(2, "next_task", r#"{"repo":"fixture"}"#),
            call(3, "next_task", r#"{"repo":"fixture","epic":"fixture:E1"}"#),
            call(4, "next_items", r#"{"repo":"fixture"}"#),
            call(5, "next_items", r#"{"repo":"fixture","task":"fixture:U1"}"#),
            call(6, "status_summary", r#"{"repo":"fixture"}"#),
            call(
                7,
                "status_summary",
                r#"{"repo":"fixture","epic":"fixture:E1"}"#,
            ),
            call(
                8,
                "status_summary",
                r#"{"repo":"fixture","epic":"fixture:E2"}"#,
            ),
            call(9, "next_task", r#"{"repo":"fixture","wave":"fixture:W1"}"#),
            call(
                10,
                "next_task",
                r#"{"repo":"fixture","epic":"fixture:E1","wave":"fixture:W1"}"#,
            ),
            call(
                11,
                "next_items",
                r#"{"repo":"fixture","wave":"fixture:W1"}"#,
            ),
            call(
                12,
                "next_items",
                r#"{"repo":"fixture","epic":"fixture:E2","wave":"fixture:W1"}"#,
            ),
            call(
                13,
                "status_summary",
                r#"{"repo":"fixture","wave":"fixture:W1"}"#,
            ),
            call(
                14,
                "status_summary",
                r#"{"repo":"fixture","epic":"fixture:E1","wave":"fixture:W1"}"#,
            ),
        ],
    );
    // The drive's server has exited, so its locks are released and the
    // test process may open the store itself.
    let store = DataRoot::new(root.path())
        .open(&RepoSlug::from_str("fixture").unwrap())
        .unwrap();
    let graph = store.graph();

    // next_task: the repo scope and the gated epic's.
    let answer = graph.next_task(None).unwrap();
    let wire = structured(&driven.responses[0]);
    assert_eq!(wire["task"], json!(answer.task.map(|id| id.to_string())));
    assert_eq!(wire["priority"], json!(answer.priority.map(|p| p.as_str())));
    assert_eq!(wire["deferred"]["total"], json!(answer.deferred.total));
    assert_eq!(wire["deferred"]["ready"], json!(answer.deferred.ready));

    let answer = graph
        .next_task_of_epic(&"fixture:E1".parse().unwrap(), None)
        .unwrap();
    let wire = structured(&driven.responses[1]);
    assert_eq!(wire["task"], json!(answer.task.map(|id| id.to_string())));
    assert_eq!(wire["priority"], json!(answer.priority.map(|p| p.as_str())));
    assert_eq!(wire["deferred"]["total"], json!(answer.deferred.total));
    assert_eq!(wire["deferred"]["ready"], json!(answer.deferred.ready));

    // next_items: the repo batch and the task-scoped batch.
    let answer = graph.next_items(None, 10).unwrap();
    let wire = structured(&driven.responses[2]);
    assert_eq!(wire["deferred"]["total"], json!(answer.deferred.total));
    assert_eq!(wire["deferred"]["ready"], json!(answer.deferred.ready));
    assert_next_items(&wire, &answer);

    let answer = graph
        .next_items_of_task(&"fixture:U1".parse().unwrap(), 10)
        .unwrap();
    let wire = structured(&driven.responses[3]);
    assert_eq!(wire["deferred"]["total"], json!(answer.deferred.total));
    assert_eq!(wire["deferred"]["ready"], json!(answer.deferred.ready));
    assert_next_items(&wire, &answer);

    // status_summary: the repo scope and both epic scopes.
    for (response, answer) in [
        (&driven.responses[4], graph.status_summary(None).unwrap()),
        (
            &driven.responses[5],
            graph
                .status_summary_of_epic(&"fixture:E1".parse().unwrap(), None)
                .unwrap(),
        ),
        (
            &driven.responses[6],
            graph
                .status_summary_of_epic(&"fixture:E2".parse().unwrap(), None)
                .unwrap(),
        ),
    ] {
        let wire = structured(response);
        assert_status_counts(&wire["epics"], &answer.epics);
        assert_status_counts(&wire["tasks"], &answer.tasks);
        assert_eq!(wire["decisions"]["open"], json!(answer.decisions.open));
        assert_eq!(wire["decisions"]["signed"], json!(answer.decisions.signed));
        assert_eq!(
            wire["decisions"]["superseded"],
            json!(answer.decisions.superseded)
        );
        assert_eq!(wire["docs"], json!(answer.docs));
        assert_eq!(wire["open"]["epics"], json!(answer.open.epics));
        assert_eq!(wire["open"]["tasks"], json!(answer.open.tasks));
        assert_eq!(wire["open"]["decisions"], json!(answer.open.decisions));
        assert_eq!(wire["deferred"]["total"], json!(answer.deferred.total));
        assert_eq!(wire["deferred"]["ready"], json!(answer.deferred.ready));
    }

    // The wave scopes (D32): alone, and ANDed with the epic.
    let wave: todo_domain::WaveId = "fixture:W1".parse().unwrap();
    let answer = graph.next_task(Some(&wave)).unwrap();
    let wire = structured(&driven.responses[7]);
    assert_eq!(wire["task"], json!(answer.task.map(|id| id.to_string())));
    assert_eq!(wire["priority"], json!(answer.priority.map(|p| p.as_str())));
    assert_eq!(wire["deferred"]["total"], json!(answer.deferred.total));
    assert_eq!(wire["deferred"]["ready"], json!(answer.deferred.ready));

    let answer = graph
        .next_task_of_epic(&"fixture:E1".parse().unwrap(), Some(&wave))
        .unwrap();
    let wire = structured(&driven.responses[8]);
    assert_eq!(wire["task"], json!(answer.task.map(|id| id.to_string())));
    assert_eq!(wire["deferred"]["total"], json!(answer.deferred.total));
    assert_eq!(wire["deferred"]["ready"], json!(answer.deferred.ready));

    let answer = graph.next_items(Some(&wave), 10).unwrap();
    let wire = structured(&driven.responses[9]);
    assert_eq!(wire["deferred"]["total"], json!(answer.deferred.total));
    assert_eq!(wire["deferred"]["ready"], json!(answer.deferred.ready));
    assert_next_items(&wire, &answer);

    let answer = graph
        .next_items_of_epic(&"fixture:E2".parse().unwrap(), Some(&wave), 10)
        .unwrap();
    let wire = structured(&driven.responses[10]);
    assert_eq!(wire["deferred"]["total"], json!(answer.deferred.total));
    assert_eq!(wire["deferred"]["ready"], json!(answer.deferred.ready));
    assert_next_items(&wire, &answer);

    for (response, answer) in [
        (
            &driven.responses[11],
            graph.status_summary(Some(&wave)).unwrap(),
        ),
        (
            &driven.responses[12],
            graph
                .status_summary_of_epic(&"fixture:E1".parse().unwrap(), Some(&wave))
                .unwrap(),
        ),
    ] {
        let wire = structured(response);
        assert_status_counts(&wire["epics"], &answer.epics);
        assert_status_counts(&wire["tasks"], &answer.tasks);
        assert_eq!(wire["decisions"]["open"], json!(answer.decisions.open));
        assert_eq!(wire["decisions"]["signed"], json!(answer.decisions.signed));
        assert_eq!(
            wire["decisions"]["superseded"],
            json!(answer.decisions.superseded)
        );
        assert_eq!(wire["docs"], json!(answer.docs));
        assert_eq!(wire["open"]["epics"], json!(answer.open.epics));
        assert_eq!(wire["open"]["tasks"], json!(answer.open.tasks));
        assert_eq!(wire["open"]["decisions"], json!(answer.open.decisions));
        assert_eq!(wire["deferred"]["total"], json!(answer.deferred.total));
        assert_eq!(wire["deferred"]["ready"], json!(answer.deferred.ready));
    }
}

// =================================================================
// The limit
// =================================================================

/// `limit`: absent means 10 — the fixture holds eleven actionable
/// tasks in the repo scope, so the cap is visible as a row count —
/// explicit limits are honoured, and the epic and task scopes are both
/// exercised.
#[test]
fn the_limit_default_is_ten_and_explicit_limits_are_honoured() {
    let root = fixture();
    let driven = drive(
        root.path(),
        &[
            call(2, "next_items", r#"{"repo":"fixture"}"#),
            call(3, "next_items", r#"{"repo":"fixture","limit":2}"#),
            call(4, "next_items", r#"{"repo":"fixture","epic":"fixture:E2"}"#),
            call(
                5,
                "next_items",
                r#"{"repo":"fixture","epic":"fixture:E2","limit":3}"#,
            ),
            call(6, "next_items", r#"{"repo":"fixture","task":"fixture:U1"}"#),
            call(
                7,
                "next_items",
                r#"{"repo":"fixture","task":"fixture:U1","limit":1}"#,
            ),
        ],
    );
    let rows = |index: usize| {
        structured(&driven.responses[index])["items"]
            .as_array()
            .expect("the batch is an array")
            .len()
    };
    assert_eq!(rows(0), 10, "the absent limit caps the batch at ten");
    assert_eq!(rows(1), 2, "an explicit limit is honoured");
    assert_eq!(rows(2), 10, "the epic scope's default caps at ten");
    assert_eq!(rows(3), 3, "the epic scope honours an explicit limit");
    assert_eq!(rows(4), 2, "the task scope lists every dependent");
    assert_eq!(rows(5), 1, "the task scope honours an explicit limit");
    // The cap is a cap: the repo scope holds eleven actionable tasks,
    // so ten rows means the limit bit, not the scope ran out.
    let store = DataRoot::new(root.path())
        .open(&RepoSlug::from_str("fixture").unwrap())
        .unwrap();
    assert_eq!(
        store
            .graph()
            .next_items(None, u64::MAX)
            .unwrap()
            .items
            .len(),
        11,
        "the fixture holds more actionable tasks than the default limit"
    );
}

// =================================================================
// Determinism
// =================================================================

/// The same request sent twice answers byte-identical responses
/// (§8) — twice within one session (the second call reads the cached
/// handle the first opened) and across two fresh spawns.
#[test]
fn the_same_request_twice_answers_byte_identical_responses() {
    let root = fixture();
    let request = call(2, "next_task", r#"{"repo":"fixture"}"#);
    let driven = drive(root.path(), &[request.clone(), request.clone()]);
    assert_eq!(driven.responses[0], driven.responses[1]);
    let again = drive(root.path(), &[request]);
    assert_eq!(driven.responses[0], again.responses[0]);
}

// =================================================================
// The two-run blocked_by order
// =================================================================

/// The two-run `blocked_by` order reaches the wire: U2's row carries
/// its own edges (U1, D2) and then the epic gate (D1) — D2 before D1
/// even though D1 < D2, which a globally sorted list would not carry —
/// and U3's row, gated by the same decision both directly and through
/// its epic, lists D1 exactly once, in the own-edges run. Pinned in the
/// golden and checked here against the domain's own `NextItem`.
#[test]
fn the_two_run_blocked_by_order_reaches_the_wire() {
    let root = fixture();
    let driven = drive(
        root.path(),
        &[call(
            6,
            "next_items",
            r#"{"repo":"fixture","task":"fixture:U1"}"#,
        )],
    );
    let wire = structured(&driven.responses[0]);
    let rows = wire["items"].as_array().expect("the batch is an array");
    assert_eq!(rows.len(), 2, "U1's dependents are U2 and U3");
    assert_eq!(rows[0]["task"], json!("fixture:U2"));
    assert_eq!(
        rows[0]["blocked_by"],
        json!(["fixture:U1", "fixture:D2", "fixture:D1"]),
        "own edges first, then the epic gate — not one sorted list"
    );
    assert_eq!(rows[1]["task"], json!("fixture:U3"));
    assert_eq!(
        rows[1]["blocked_by"],
        json!(["fixture:U1", "fixture:D1"]),
        "the decision gating both the task and its epic appears once"
    );
    // And against the domain's own answer, element-wise in order.
    let store = DataRoot::new(root.path())
        .open(&RepoSlug::from_str("fixture").unwrap())
        .unwrap();
    let answer = store
        .graph()
        .next_items_of_task(&"fixture:U1".parse().unwrap(), 10)
        .unwrap();
    for (row, expected) in rows.iter().zip(&answer.items) {
        let blocked_by: Vec<String> = expected
            .blocked_by
            .iter()
            .map(|end| end.to_string())
            .collect();
        assert_eq!(row["blocked_by"], json!(blocked_by));
    }
}

// =================================================================
// The priority echo (D17)
// =================================================================

/// The triage surfaces echo the agent-set priority: `next_task`'s
/// answer carries the chosen task's (U9 high on the repo scope, null
/// on the gated E1 scope's None answer), and every `next_items` row
/// carries its own — the fixture's U9/U10/U11 pin high/medium/low
/// beside the nulls, in the repo batch and the task-scoped one. The
/// domain agreement test pins the same fields against the domain's
/// own answers; this pins the values an agent picks by.
#[test]
fn next_task_and_next_items_rows_carry_their_priority() {
    let root = fixture();
    let driven = drive(
        root.path(),
        &[
            call(2, "next_task", r#"{"repo":"fixture"}"#),
            call(3, "next_task", r#"{"repo":"fixture","epic":"fixture:E1"}"#),
            call(4, "next_items", r#"{"repo":"fixture"}"#),
            call(5, "next_items", r#"{"repo":"fixture","task":"fixture:U1"}"#),
        ],
    );
    // next_task: the chosen task's priority beside its id, and None
    // on the None answer.
    let wire = structured(&driven.responses[0]);
    assert_eq!(wire["task"], json!("fixture:U9"));
    assert_eq!(wire["priority"], json!("high"));
    let wire = structured(&driven.responses[1]);
    assert_eq!(wire["task"], json!(null));
    assert_eq!(wire["priority"], json!(null));

    // next_items: the repo batch's first three rows pin the three
    // distinct values, the task scope's rows the nulls.
    let wire = structured(&driven.responses[2]);
    let rows = wire["items"].as_array().expect("the batch is an array");
    assert_eq!(rows[0]["task"], json!("fixture:U9"));
    assert_eq!(rows[0]["priority"], json!("high"));
    assert_eq!(rows[1]["task"], json!("fixture:U10"));
    assert_eq!(rows[1]["priority"], json!("medium"));
    assert_eq!(rows[2]["task"], json!("fixture:U11"));
    assert_eq!(rows[2]["priority"], json!("low"));
    assert_eq!(rows[3]["priority"], json!(null));
    let wire = structured(&driven.responses[3]);
    let rows = wire["items"].as_array().expect("the batch is an array");
    assert_eq!(rows[0]["task"], json!("fixture:U2"));
    assert_eq!(rows[0]["priority"], json!(null));
    assert_eq!(rows[1]["task"], json!("fixture:U3"));
    assert_eq!(rows[1]["priority"], json!(null));
}

/// The null spelling: an unset priority serializes as `null`, and the
/// key is present — never omitted. `serde_json`'s indexing answers
/// `Null` for a missing key too, so the pin is the key's presence in
/// the parsed object: a `skip_serializing_if` drift on the DTO field
/// omits the key and fails here, where a value comparison alone
/// would not notice.
#[test]
fn an_unset_priority_serializes_as_null_never_omitted() {
    let root = fixture();
    let driven = drive(
        root.path(),
        &[
            call(2, "next_task", r#"{"repo":"fixture","epic":"fixture:E1"}"#),
            call(3, "next_items", r#"{"repo":"fixture"}"#),
        ],
    );
    // The None answer's priority: present and null.
    let wire = structured(&driven.responses[0])
        .as_object()
        .expect("the answer is an object")
        .clone();
    assert!(wire.contains_key("priority"), "the key is present");
    assert_eq!(wire["priority"], json!(null));
    // A null-priority row: present and null (U12 carries none).
    let batch = structured(&driven.responses[1]);
    let rows = batch["items"].as_array().expect("the batch is an array");
    let row = rows[3].as_object().expect("a row is an object").clone();
    assert_eq!(row["task"], json!("fixture:U12"));
    assert!(row.contains_key("priority"), "the key is present");
    assert_eq!(row["priority"], json!(null));
}

// =================================================================
// The assertion helpers
// =================================================================

/// Walks a parsed response and asserts no `description` string
/// anywhere carries a line break — the single-line rule for every doc
/// comment that becomes a schema description. A `description` key
/// whose value is an object is a *property* of that name (an output
/// DTO field, e.g. the epic's prose field), not a doc string; the
/// recursion still checks the schema object's own inner descriptions.
fn assert_no_newline_in_descriptions(value: &Value, path: &str) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                if key == "description"
                    && let Some(text) = inner.as_str()
                {
                    assert!(
                        !text.contains('\n'),
                        "a description carries a line break at {path}: {text:?}"
                    );
                }
                assert_no_newline_in_descriptions(inner, &format!("{path}.{key}"));
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                assert_no_newline_in_descriptions(item, &format!("{path}[{index}]"));
            }
        }
        _ => {}
    }
}

/// Asserts one wire batch against the domain's answer, row for row.
fn assert_next_items(wire: &Value, answer: &todo_domain::NextItems) {
    let rows = wire["items"].as_array().expect("the batch is an array");
    assert_eq!(rows.len(), answer.items.len());
    for (row, expected) in rows.iter().zip(&answer.items) {
        assert_eq!(row["task"], json!(expected.task.to_string()));
        let blocked_by: Vec<String> = expected
            .blocked_by
            .iter()
            .map(|end| end.to_string())
            .collect();
        assert_eq!(row["blocked_by"], json!(blocked_by));
        let blocks: Vec<String> = expected.blocks.iter().map(|id| id.to_string()).collect();
        assert_eq!(row["blocks"], json!(blocks));
        assert_eq!(row["weight"], json!(expected.weight));
        assert_eq!(row["actionable"], json!(expected.actionable));
        assert_eq!(
            row["priority"],
            json!(expected.priority.map(|p| p.as_str()))
        );
    }
}

/// Asserts one wire counts block against the domain's counts.
fn assert_status_counts(wire: &Value, counts: &StatusCounts) {
    for (name, count) in [
        ("open", counts.open),
        ("in_work", counts.in_work),
        ("blocked", counts.blocked),
        ("deferred", counts.deferred),
        ("closed", counts.closed),
        ("wontfix", counts.wontfix),
    ] {
        assert_eq!(wire[name], json!(count), "count {name}");
    }
}
