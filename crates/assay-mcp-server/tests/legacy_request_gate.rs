//! The legacy stdio wire read through one request gate and one `tools/call` executor (#2483).
//!
//! Every test here drives the built `assay-mcp-server` binary over stdio. Two kinds of claim:
//!
//! - **Unchanged bytes.** `fixtures/legacy_wire/session.jsonl` is a representative legacy session:
//!   every accepted handshake revision and its fallback, `ping`, `tools/list` with and without a
//!   declared revision, all six tools on an allowed, a denied and a failing path, the envelope
//!   faults, the existing `-32022` and `-32601` refusals, notifications, and the lines that stay
//!   silent. `session.stdout` is what the binary built from main `7592aa909` wrote for it, with the
//!   crate version replaced by a placeholder. Any byte that differs fails the test. Serving
//!   2026-07-28 (#2483 slice B) moved exactly two recorded lines, both answers to a request that
//!   declares a revision outside the handshake era: the `tools/list` declaring `2026-07-28`
//!   without client capabilities is now the modern arm's `-32602`, and the `-32022` for
//!   `2099-01-01` lists `2026-07-28` as supported. Every other line is the 7592aa909 bytes.
//! - **Named refusals.** A request whose declared revision cannot be read, and a request whose
//!   `jsonrpc` member is not `"2.0"`, used to be served. Each is now refused with one fixed error,
//!   and a notification of either shape stays silent.
//!
//! The decision event and the traceparent it carries are asserted here too, on the legacy path,
//! because the executor that emits them is shared with the modern adapter: removing either from the
//! executor has to turn a legacy test red, not only an adapter test.

use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

const META_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const TRACEPARENT: &str = "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01";

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/legacy_wire")
}

/// Feed `input` to a fresh server on stdin, close stdin, and collect everything it wrote.
///
/// Every `ASSAY_*` variable is removed from the child's environment: the timeout, size limits,
/// log level and auth settings all live under that prefix, and the golden bytes describe the
/// defaults.
fn run_session(input: &str, extra_env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_assay-mcp-server"));
    for (name, _) in std::env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("ASSAY_")
        {
            command.env_remove(name);
        }
    }
    for (name, value) in extra_env {
        command.env(name, value);
    }
    let mut child = command
        .arg("--policy-root")
        .arg(fixture_dir().join("policies"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn assay-mcp-server");
    child
        .stdin
        .take()
        .expect("child stdin")
        .write_all(input.as_bytes())
        .expect("write session");
    let output = child.wait_with_output().expect("wait for server");
    assert!(
        output.status.success(),
        "server failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn run_lines(lines: &[Value]) -> Output {
    let input: String = lines.iter().map(|line| format!("{line}\n")).collect();
    run_session(&input, &[])
}

fn responses(output: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).expect("stdout line is JSON"))
        .collect()
}

/// Structured stderr log records whose `fields.event` equals `event`.
fn log_events(output: &Output, event: &str) -> Vec<Value> {
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|record| record["fields"]["event"] == event)
        .collect()
}

fn decisions(output: &Output) -> Vec<Value> {
    log_events(output, "tool_decision")
        .iter()
        .map(|record| {
            serde_json::from_str(
                record["fields"]["decision"]
                    .as_str()
                    .expect("decision is a JSON string"),
            )
            .expect("decision parses")
        })
        .collect()
}

fn request(id: Value, method: &str, params: Option<Value>) -> Value {
    let mut line = json!({"jsonrpc": "2.0", "id": id, "method": method});
    if let Some(params) = params {
        line["params"] = params;
    }
    line
}

fn assert_malformed_metadata_refusal(response: &Value, id: &Value) {
    assert_eq!(
        response,
        &json!({
            "jsonrpc": "2.0",
            "error": {
                "code": -32602,
                "message": "Invalid params",
                "data": {"kind": "malformed_request_metadata"}
            },
            "id": id
        }),
        "malformed request metadata must be refused with the fixed -32602 shape"
    );
}

/// The whole representative legacy session, byte for byte. Only the crate version is substituted,
/// so a release bump does not read as a wire change.
///
/// The recorded bytes describe the default build. The `test-outbound` build advertises a seventh,
/// test-only tool by design, so its `tools/list` differs and the comparison does not apply there.
#[cfg(not(feature = "test-outbound"))]
#[test]
fn legacy_session_bytes_are_unchanged() {
    const VERSION_PLACEHOLDER: &str = "@CARGO_PKG_VERSION@";
    let session = std::fs::read_to_string(fixture_dir().join("session.jsonl")).expect("session");
    let expected = std::fs::read_to_string(fixture_dir().join("session.stdout"))
        .expect("recorded stdout")
        .replace(VERSION_PLACEHOLDER, env!("CARGO_PKG_VERSION"));
    let output = run_session(&session, &[]);
    let actual = String::from_utf8(output.stdout).expect("stdout is UTF-8");

    // Line by line first, so a failure names the response that moved rather than dumping both.
    for (index, (actual_line, expected_line)) in actual.lines().zip(expected.lines()).enumerate() {
        assert_eq!(
            actual_line,
            expected_line,
            "legacy response {} changed bytes",
            index + 1
        );
    }
    assert_eq!(
        actual.lines().count(),
        expected.lines().count(),
        "legacy session produced a different number of response lines"
    );
    assert_eq!(actual, expected, "legacy session bytes changed");
}

/// The recorded session has to keep exercising what it claims to: each of the six tools, and one
/// decision event per policy call. Without this, a golden that lost its tool calls would still
/// pass the byte comparison above.
#[cfg(not(feature = "test-outbound"))]
#[test]
fn legacy_session_covers_every_tool_and_records_each_policy_decision() {
    let session = std::fs::read_to_string(fixture_dir().join("session.jsonl")).expect("session");
    let called: std::collections::BTreeSet<String> = session
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|line| line["method"] == "tools/call")
        .filter_map(|line| line["params"]["name"].as_str().map(str::to_owned))
        .collect();
    let advertised: std::collections::BTreeSet<String> = assay_mcp_server::tools::list_tools()
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect();
    assert!(
        advertised.is_subset(&called),
        "session must call every advertised tool; missing {:?}",
        advertised.difference(&called).collect::<Vec<_>>()
    );

    let output = run_session(&session, &[]);
    let decided: Vec<Value> = decisions(&output);
    let decided_tools: Vec<&str> = decided
        .iter()
        .map(|decision| decision["tool"]["name"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        decided_tools.len(),
        13,
        "one tool_decision per policy call in the session: {decided_tools:?}"
    );
    assert!(
        !decided_tools.contains(&"assay_server_identity"),
        "the identity tool takes no policy decision: {decided_tools:?}"
    );
}

/// The decision event carries the request's `_meta.traceparent`, on the legacy path.
#[test]
fn legacy_tool_decision_carries_the_propagated_traceparent() {
    let call = |id: u64, meta: Value| {
        request(
            json!(id),
            "tools/call",
            Some(json!({
                "name": "assay_check_args",
                "arguments": {
                    "tool": "discount_tool",
                    "arguments": {"percent": 10},
                    "policy": "discount.yaml"
                },
                "_meta": meta
            })),
        )
    };
    let output = run_lines(&[
        call(1, json!({"traceparent": TRACEPARENT})),
        call(
            2,
            json!({META_KEY: "2025-11-25", "traceparent": TRACEPARENT}),
        ),
        call(3, json!({"traceparent": "not-a-traceparent"})),
        call(4, json!({})),
    ]);
    let correlations: Vec<Value> = decisions(&output)
        .iter()
        .map(|decision| decision["correlation"].clone())
        .collect();
    let propagated = json!({
        "basis": "propagated_trace_context",
        "traceparent": TRACEPARENT,
        "source_class": "propagated"
    });
    assert_eq!(
        correlations,
        vec![
            propagated.clone(),
            propagated,
            json!({"basis": "malformed_trace_context", "traceparent": null, "source_class": null}),
            json!({"basis": "none", "traceparent": null, "source_class": null}),
        ]
    );
}

/// A forced timeout on the legacy path fails closed and is still recorded as a decision.
///
/// Forced through `check_args`'s debug-build hook, which sleeps 50 ms for a policy path that
/// contains `slow`, so a 1 ms budget always expires. A zero budget does not: tokio rounds the
/// deadline up to its 1 ms tick and a fast policy read can still win.
#[test]
fn legacy_timeout_fails_closed_and_is_recorded() {
    let line = request(
        json!(1),
        "tools/call",
        Some(json!({
            "name": "assay_check_args",
            "arguments": {"tool": "discount_tool", "arguments": {"percent": 10}, "policy": "slow.yaml"},
            "_meta": {"traceparent": TRACEPARENT}
        })),
    );
    let output = run_session(&format!("{line}\n"), &[("ASSAY_MCP_TIMEOUT_MS", "1")]);
    let responses = responses(&output);
    assert_eq!(responses.len(), 1, "{responses:?}");
    let result = &responses[0]["result"];
    assert_eq!(result["isError"], true, "{result}");
    assert_eq!(
        result["structuredContent"],
        json!({"allowed": false, "error": {"code": "E_TIMEOUT", "message": "Tool execution timed out"}}),
        "{result}"
    );
    assert_eq!(log_events(&output, "tool_call_timeout").len(), 1);
    let decided = decisions(&output);
    assert_eq!(decided.len(), 1, "{decided:?}");
    assert_eq!(decided[0]["correlation"]["traceparent"], TRACEPARENT);
}

/// A numeric declared revision was served as if absent. It is refused before dispatch now, on
/// every method, and no tool runs.
#[test]
fn numeric_declared_revision_is_refused() {
    let output = run_lines(&[
        request(
            json!(1),
            "tools/list",
            Some(json!({"_meta": {META_KEY: 20_251_125}})),
        ),
        request(
            json!(2),
            "tools/call",
            Some(json!({
                "name": "assay_check_args",
                "arguments": {"tool": "discount_tool", "arguments": {"percent": 10}, "policy": "discount.yaml"},
                "_meta": {META_KEY: 20_251_125}
            })),
        ),
    ]);
    let responses = responses(&output);
    assert_eq!(responses.len(), 2, "{responses:?}");
    assert_malformed_metadata_refusal(&responses[0], &json!(1));
    assert_malformed_metadata_refusal(&responses[1], &json!(2));
    assert!(
        decisions(&output).is_empty(),
        "a refused tools/call must not execute"
    );
}

/// `"jsonrpc": "1.0"` was served. It is refused now with `-32600`, echoing the id.
#[test]
fn wrong_jsonrpc_version_is_refused() {
    let mut lines = Vec::new();
    for (id, version) in [(1, "1.0"), (2, "2.1"), (3, ""), (4, "2.0 ")] {
        let mut line = request(json!(id), "tools/list", Some(json!({})));
        line["jsonrpc"] = json!(version);
        lines.push(line);
    }
    let mut call = request(
        json!(5),
        "tools/call",
        Some(json!({"name": "assay_server_identity", "arguments": {}})),
    );
    call["jsonrpc"] = json!("1.0");
    lines.push(call);
    let output = run_lines(&lines);
    let responses = responses(&output);
    assert_eq!(responses.len(), 5, "{responses:?}");
    for (response, id) in responses.iter().zip(1..) {
        assert_eq!(
            response,
            &json!({
                "jsonrpc": "2.0",
                "error": {"code": -32600, "message": "Invalid Request"},
                "id": id
            })
        );
    }
    assert!(log_events(&output, "tool_call_start").is_empty());
}

/// Every shape the revision reader cannot read is refused with one error, whatever the method,
/// before any method-specific validation runs. The table is the PR's list of what moved.
#[test]
fn every_unreadable_revision_shape_is_refused_before_dispatch() {
    let shapes: Vec<(&str, Value)> = vec![
        ("params array", json!([])),
        ("params string", json!("x")),
        ("params number", json!(7)),
        ("params null", Value::Null),
        ("_meta number", json!({"_meta": 7})),
        ("_meta array", json!({"_meta": []})),
        ("_meta null", json!({"_meta": null})),
        ("version null", json!({"_meta": {META_KEY: null}})),
        ("version number", json!({"_meta": {META_KEY: 20_251_125}})),
        ("version object", json!({"_meta": {META_KEY: {}}})),
        ("version bool", json!({"_meta": {META_KEY: true}})),
        ("version not a date", json!({"_meta": {META_KEY: "latest"}})),
        ("version empty", json!({"_meta": {META_KEY: ""}})),
        (
            "version impossible date",
            json!({"_meta": {META_KEY: "2026-02-31"}}),
        ),
    ];
    let methods = [
        "tools/list",
        "ping",
        "tools/call",
        "initialize",
        "no/such",
        "notifications/initialized",
    ];
    let mut lines = Vec::new();
    let mut expected = Vec::new();
    for (shape_index, (_, params)) in shapes.iter().enumerate() {
        for (method_index, method) in methods.iter().enumerate() {
            let id = json!(format!("{shape_index}-{method_index}"));
            let mut params = params.clone();
            // A tools/call that would otherwise execute: the refusal must come first.
            if *method == "tools/call" {
                if let Some(object) = params.as_object_mut() {
                    object.insert("name".into(), json!("assay_server_identity"));
                    object.insert("arguments".into(), json!({}));
                }
            }
            lines.push(request(id.clone(), method, Some(params)));
            expected.push(id);
        }
    }
    let output = run_lines(&lines);
    let responses = responses(&output);
    assert_eq!(responses.len(), expected.len(), "{responses:?}");
    for (response, id) in responses.iter().zip(&expected) {
        assert_malformed_metadata_refusal(response, id);
    }
    assert!(log_events(&output, "tool_call_start").is_empty());
}

/// A version that reads as a date keeps the `-32022` refusal with its `requested` echo; only a
/// version that is not a date moved, from `-32022` to `-32602`. `2025-03-26` is a published MCP
/// revision this server does not implement; `supported` lists every revision it serves,
/// `2026-07-28` included.
#[test]
fn unsupported_dates_keep_32022_and_non_dates_move_to_32602() {
    let output = run_lines(&[
        request(
            json!(1),
            "tools/list",
            Some(json!({"_meta": {META_KEY: "2099-01-01"}})),
        ),
        request(
            json!(2),
            "tools/list",
            Some(json!({"_meta": {META_KEY: "2025-03-26"}})),
        ),
        request(
            json!(3),
            "tools/list",
            Some(json!({"_meta": {META_KEY: "not-a-version"}})),
        ),
    ]);
    let responses = responses(&output);
    assert_eq!(responses.len(), 3, "{responses:?}");
    for (response, requested) in responses.iter().zip(["2099-01-01", "2025-03-26"]) {
        assert_eq!(response["error"]["code"], -32022, "{response}");
        assert_eq!(response["error"]["data"]["requested"], requested);
        assert_eq!(
            response["error"]["data"]["supported"],
            json!(["2024-11-05", "2025-06-18", "2025-11-25", "2026-07-28"])
        );
    }
    assert_malformed_metadata_refusal(&responses[2], &json!(3));
}

/// Notifications stay silent whatever they carry. A response to any of them would be read under
/// the trailing ping's id and fail the exact comparison.
#[test]
fn refused_shapes_stay_silent_as_notifications() {
    let mut lines = vec![
        json!({"jsonrpc": "1.0", "method": "tools/list", "params": {}}),
        json!({"jsonrpc": "2.0", "method": "tools/list", "params": {"_meta": {META_KEY: 20_251_125}}}),
        json!({"jsonrpc": "2.0", "method": "tools/list", "params": []}),
        json!({"jsonrpc": "2.0", "method": "ping", "params": null}),
        json!({"jsonrpc": "2.0", "method": "tools/call", "params": {"name": "assay_server_identity", "arguments": {}, "_meta": 7}}),
    ];
    lines.push(request(json!(99), "ping", None));
    let output = run_lines(&lines);
    assert_eq!(
        responses(&output),
        vec![json!({"jsonrpc": "2.0", "result": {}, "id": 99})]
    );
}
