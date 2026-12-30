//! Exercise the offline command, including both byte bindings and the absence of a link.
use assert_cmd::Command;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;

fn hash(line: &str) -> String {
    hex::encode(Sha256::digest(line))
}

fn turn() -> Value {
    json!({"scope":"capture","session":"s","script_ids":["A","B"]})
}

fn pair(seq: u64, parent: Option<&str>) -> (Value, String) {
    let mut meta = json!({"agent-session-id":"s"});
    if let Some(id) = parent {
        meta["agent-tool-call-request-id"] = json!(id);
    }
    pair_with_meta(seq, meta)
}

fn pair_with_meta(seq: u64, meta: Value) -> (Value, String) {
    // Deliberately reuse the RPC ID and tool across occurrences.
    let request = format!(
        "{}\n",
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call",
        "params":{"name":"write","arguments":{"private":"SECRET"},"_meta":meta}})
    );
    let event = format!("event-{seq}");
    let decision = format!(
        "{}\n",
        json!({"specversion":"1.0","id":event,
        "type":"assay.tool.decision","source":"urn:assay:test","time":"2026-12-15T00:00:00Z",
        "data":{"tool":"write","decision":"deny","reason_code":"P_TOOL_NOT_ALLOWED",
        "tool_call_id":"req_7","request_id":7}})
    );
    let receipt = json!({"schema":"assay.request_decision_receipt.v0","scope":"capture",
        "sequence":seq,"assertion_basis":"caller_asserted","decision_event_id":event,
        "decision_sha256":hash(&decision),"request_line":request,"request_bytes":request.len(),
        "request_sha256":hash(&request),"metadata_pointer":"/params/_meta",
        "declared_protocol_version_state":"absent","declared_protocol_version":null,
        "rpc_id_present":true,"rpc_id":7});
    (receipt, decision)
}

fn run(context: Value, rows: &[(Value, String)], code: i32) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    let receipts: String = rows.iter().map(|(r, _)| format!("{r}\n")).collect();
    let decisions: String = rows.iter().rev().map(|(_, d)| d.as_str()).collect();
    for (name, body) in [
        ("turn", context.to_string()),
        ("receipts", receipts),
        ("decisions", decisions),
    ] {
        fs::write(dir.path().join(name), body).unwrap();
    }
    let output = Command::cargo_bin("assay")
        .unwrap()
        .current_dir(dir.path())
        .args([
            "evidence",
            "correlate-scripts",
            "--turn",
            "turn",
            "--receipts",
            "receipts",
            "--decisions",
            "decisions",
        ])
        .assert()
        .code(code);
    let out = output.get_output();
    assert!(!String::from_utf8_lossy(&out.stderr).contains("SECRET"));
    if code != 0 {
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("script correlation refused"));
        return vec![];
    }
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn parallel_calls_keep_coordinates_even_when_log_order_differs() {
    let observation = json!({"schema":"assay.request_observation.v0","scope":"capture","sequence":1,
        "assertion_basis":"observed_on_wire","request_line":"{}\n","request_bytes":3,
        "request_sha256":hash("{}\n"),"rpc_id_present":false,"rpc_id":null,
        "kind":"answer","call_link":"unlinked","call_id":null});
    let rows = run(
        turn(),
        &[
            pair(0, Some("B")),
            (observation, String::new()),
            pair(2, Some("A")),
        ],
        0,
    );
    assert_eq!(
        rows,
        vec![
            json!({"scope":"capture","sequence":0,"decision_event_id":"event-0",
        "script_correlation":"caller_asserted","agent-tool-call-request-id":"B",
        "earlier_equal_sequence":null}),
            json!({"scope":"capture","sequence":2,"decision_event_id":"event-2",
        "script_correlation":"caller_asserted","agent-tool-call-request-id":"A",
        "earlier_equal_sequence":0})
        ]
    );
}

#[test]
fn separated_matches_are_ambiguous() {
    let mut ctx = turn();
    ctx["script_ids"] = json!(["A", "B", "A"]);
    let rows = run(ctx, &[pair(0, Some("A"))], 0);
    assert_eq!(rows[0]["script_correlation"], "ambiguous");
    assert!(rows[0].get("agent-tool-call-request-id").is_none());
}

#[test]
fn unrelated_duplicates_preserve_the_unique_match() {
    let mut ctx = turn();
    ctx["script_ids"] = json!(["A", "B", "B"]);
    let rows = run(ctx, &[pair(0, Some("A"))], 0);
    assert_eq!(rows[0]["script_correlation"], "caller_asserted");
    assert_eq!(rows[0]["agent-tool-call-request-id"], "A");
}

#[test]
fn matching_reference_without_observed_session_stays_unlinked() {
    let pair = pair_with_meta(0, json!({"agent-tool-call-request-id": "A"}));
    let rows = run(turn(), &[pair], 0);
    assert_eq!(rows[0]["script_correlation"], "unlinked");
    assert!(rows[0].get("agent-tool-call-request-id").is_none());
}

#[test]
fn never_guess_a_parent() {
    for (field, value, reference, expected) in [
        ("script_ids", json!(["A", "A"]), Some("A"), "ambiguous"),
        ("script_ids", json!(["A", "B"]), None, "ambiguous"),
        ("script_ids", json!(["A"]), None, "unlinked"),
        ("script_ids", json!(["B", "C"]), Some("A"), "unlinked"),
        ("session", json!("other"), Some("A"), "unlinked"),
        ("session", json!("other"), None, "unlinked"),
        ("session", Value::Null, Some("A"), "unlinked"),
        ("scope", json!("other"), Some("A"), "unlinked"),
    ] {
        let mut ctx = turn();
        ctx[field] = value;
        let rows = run(ctx, &[pair(0, reference)], 0);
        assert_eq!(rows[0]["script_correlation"], expected);
        assert!(rows[0].get("agent-tool-call-request-id").is_none());
    }
}

#[test]
fn rejects_corrupt_or_unpaired_inputs_before_printing() {
    for change in 0..10 {
        let (mut r, mut d) = pair(1, Some("B"));
        match change {
            0 => {
                r["request_line"] = json!(r["request_line"]
                    .as_str()
                    .unwrap()
                    .replace("SECRET", "secret"))
            }
            1 => d = d.replace("deny", "allow"),
            2 => r["scope"] = json!("other"),
            3 => r["sequence"] = json!(0),
            4 => r["rpc_id"] = json!("7"),
            5 => d.clear(),
            6 => d.push_str(&pair(2, None).1),
            7 => {
                let raw = r["request_line"]
                    .as_str()
                    .unwrap()
                    .replace("\"id\":7", "\"id\":7,\"id\":7");
                r["request_bytes"] = json!(raw.len());
                r["request_sha256"] = json!(hash(&raw));
                r["request_line"] = json!(raw);
            }
            8 => {
                d = d.replace("write", "other");
                r["decision_sha256"] = json!(hash(&d));
            }
            _ => r["schema"] = json!("unknown"),
        }
        run(turn(), &[pair(0, Some("A")), (r, d)], 2);
    }
}

#[test]
fn no_id_coercion_or_cross_session_fallback() {
    let mut ctx = turn();
    ctx["script_ids"] = json!([7, 8]);
    let rows = run(ctx, &[pair(0, Some("7")), pair(1, None)], 0);
    assert_eq!(rows[0]["script_correlation"], "unlinked");
    assert_eq!(rows[1]["script_correlation"], "ambiguous");
}

#[test]
fn refuses_duplicate_event_identity_and_excess_input() {
    let (mut second, _) = pair(1, Some("A"));
    let first = pair(0, Some("A"));
    second["decision_event_id"] = first.0["decision_event_id"].clone();
    second["decision_sha256"] = first.0["decision_sha256"].clone();
    run(turn(), &[first.clone(), (second, first.1)], 2);
    let rows: Vec<_> = (0..49).map(|i| pair(i, None)).collect();
    run(turn(), &rows, 2);
    let mut ctx = turn();
    ctx["session"] = json!("s".repeat(65537));
    run(ctx, &[pair(0, None)], 2);
}

#[test]
fn wrap_omits_call_id_for_a_roots_ask_without_a_pending_call() {
    let line = "{\"method\":\"roots/list\",\"jsonrpc\":\"2.0\",\"id\":0}\n";
    let ask = json!({"schema":"assay.request_observation.v0","scope":"capture","sequence":0,
        "assertion_basis":"observed_on_wire","request_line":line,"request_bytes":line.len(),
        "request_sha256":hash(line),"rpc_id_present":true,"rpc_id":0,
        "kind":"ask","call_link":"unlinked"});
    let rows = run(turn(), &[(ask.clone(), String::new()), pair(1, None)], 0);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["sequence"], 1);
    let mut invalid = ask;
    invalid["call_link"] = json!("unique");
    run(turn(), &[(invalid, String::new()), pair(1, None)], 2);
}

#[test]
fn rejects_stale_metadata_and_event_references() {
    for (field, value) in [
        ("decision_event_id", json!("event-1")),
        ("declared_protocol_version_state", json!("malformed")),
        ("assertion_basis", json!("observed_on_wire")),
        ("request_bytes", json!(1)),
    ] {
        let (mut r, d) = pair(0, Some("A"));
        r[field] = value;
        run(turn(), &[(r, d)], 2);
    }
}

/// A pair whose `params` are given as JSON text, so a number keeps its spelling.
fn pair_with(seq: u64, parent: Option<&str>, params: &str) -> (Value, String) {
    let (mut receipt, decision) = pair(seq, parent);
    let meta = parent.map_or(r#"{"agent-session-id":"s"}"#.to_owned(), |id| {
        format!(r#"{{"agent-session-id":"s","agent-tool-call-request-id":"{id}"}}"#)
    });
    let request = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"tools/call\",\"params\":{{\"name\":\"write\",{params}\"_meta\":{meta}}}}}\n"
    );
    receipt["request_bytes"] = json!(request.len());
    receipt["request_sha256"] = json!(hash(&request));
    receipt["request_line"] = json!(request);
    (receipt, decision)
}

fn earlier(rows: &[(Value, String)]) -> Vec<Value> {
    run(turn(), rows, 0)
        .into_iter()
        .map(|row| {
            assert!(row
                .as_object()
                .unwrap()
                .contains_key("earlier_equal_sequence"));
            row["earlier_equal_sequence"].clone()
        })
        .collect()
}

#[test]
fn a_write_sent_twice_by_one_script_names_the_first() {
    let rows = run(
        turn(),
        &[
            pair_with(0, Some("A"), r#""arguments":{"data":"SECRET"},"#),
            pair_with(1, Some("A"), r#""arguments":{"data":"SECRET"},"#),
            pair_with(2, Some("B"), r#""arguments":{"data":"other"},"#),
            pair_with(3, Some("A"), r#""arguments":{"data":"SECRET"},"#),
        ],
        0,
    );
    let seen: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r["agent-tool-call-request-id"].clone(),
                r["earlier_equal_sequence"].clone(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            (json!("A"), Value::Null),
            (json!("A"), json!(0)),
            (json!("B"), Value::Null),
            (json!("A"), json!(0)),
        ]
    );
    assert!(!json!(rows).to_string().contains("SECRET"));
}

#[test]
fn equal_means_the_same_parameters_apart_from_meta() {
    for (first, second, equal, why) in [
        (
            r#""arguments":{"a":1,"b":[2]},"#,
            r#""arguments":{"b":[2],"a":1},"#,
            true,
            "key order",
        ),
        (
            r#""arguments":{"a":"\u0078"},"#,
            r#""arguments":{"a":"x"},"#,
            true,
            "string escape",
        ),
        (
            r#""arguments":{"a":[1,2]},"#,
            r#""arguments":{"a":[2,1]},"#,
            false,
            "array order",
        ),
        (
            r#""arguments":{"n":9007199254740993},"#,
            r#""arguments":{"n":9007199254740992},"#,
            false,
            "past 2^53",
        ),
        (
            r#""arguments":{"n":18446744073709551617},"#,
            r#""arguments":{"n":18446744073709551616},"#,
            false,
            "past 2^64",
        ),
        (
            r#""arguments":{"n":0.1000000000000000055},"#,
            r#""arguments":{"n":0.1},"#,
            false,
            "decimal text",
        ),
        (
            r#""arguments":{"n":1},"#,
            r#""arguments":{"n":"1"},"#,
            false,
            "number or string",
        ),
        ("", r#""arguments":{},"#, false, "missing or empty"),
        ("", r#""arguments":null,"#, false, "missing or null"),
        (
            r#""arguments":{},"#,
            r#""arguments":{},"inputResponses":{"q":"y"},"#,
            false,
            "answered retry",
        ),
    ] {
        let expected = if equal { json!(0) } else { Value::Null };
        assert_eq!(
            earlier(&[
                pair_with(0, Some("A"), first),
                pair_with(1, Some("A"), second)
            ]),
            vec![Value::Null, expected],
            "{why}"
        );
    }
}

#[test]
fn an_equal_request_stays_visible_without_a_known_script() {
    // An observation takes sequence 0, so a row position would name the wrong request.
    let line = "{}\n";
    let observation = json!({"schema":"assay.request_observation.v0","scope":"capture","sequence":0,
        "assertion_basis":"observed_on_wire","request_line":line,"request_bytes":line.len(),
        "request_sha256":hash(line),"rpc_id_present":false,"rpc_id":null,
        "kind":"answer","call_link":"unlinked","call_id":null});
    let args = r#""arguments":{"a":1},"#;
    let rows = run(
        turn(),
        &[
            (observation, String::new()),
            pair_with(1, None, args),
            pair_with(2, None, args),
        ],
        0,
    );
    assert_eq!(rows[1]["script_correlation"], "ambiguous");
    assert_eq!(rows[1]["earlier_equal_sequence"], 1);
}
