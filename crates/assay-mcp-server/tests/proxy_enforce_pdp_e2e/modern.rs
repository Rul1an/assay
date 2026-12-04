use crate::support::*;
use assay_common::limits::{LimitKind, LimitReader};
use assay_core::mcp::parse_unique_json;
use serde_json::{json, Value};
use std::io::Read;

fn metadata() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {}
    })
}

#[test]
fn discovery_reaches_the_modern_upstream() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("methods.log");
    let policy = write_file(dir.path(), "policy.yaml", ALLOW_ACME);
    let mut conn = Conn::attach(spawn_enforce(
        &log,
        &policy,
        &approved_baseline_path(),
        "modern_complete",
    ));
    conn.send(
        json!({"jsonrpc":"2.0","id":1,"method":"server/discover","params":{"_meta":metadata()}}),
    );
    let reply = conn.read_response();
    assert_eq!(
        reply["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"], "mock-upstream",
        "{reply}"
    );
    let mut call = deploy_key_call();
    call["params"]["_meta"] = metadata();
    conn.send(call);
    let reply = conn.read_response();
    assert_eq!(reply["result"]["content"][0]["text"], "forwarded-ok");
    conn.shutdown();
    assert_eq!(
        std::fs::read_to_string(log)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["server/discover", "tools/list", "tools/call"]
    );
}

fn check_modern_call(mode: &str, client_lists: bool, allowed: bool) {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("methods.log");
    let decisions = dir.path().join("decisions.ndjson");
    let policy = write_file(dir.path(), "policy.yaml", ALLOW_ACME);
    let establish = dir.path().join("establish.ndjson");
    let mut conn = Conn::attach(spawn_enforce_recording(
        &log,
        &policy,
        &approved_baseline_path(),
        mode,
        &decisions,
        &establish,
        None,
    ));
    if client_lists {
        conn.send(
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{"_meta":metadata()}}),
        );
        let list = conn.read_response();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 2);
    }
    let mut call = deploy_key_call();
    call["params"]["_meta"] = metadata();
    conn.send(call);
    let reply = conn.read_response();
    conn.shutdown();
    let methods = std::fs::read_to_string(log).unwrap();
    // This fixture emits one short decision. Reject overflow before parsing the whole record.
    let mut decision_json = String::new();
    LimitReader::new(
        std::fs::File::open(decisions).unwrap(),
        4096,
        LimitKind::SourceBytes,
    )
    .read_to_string(&mut decision_json)
    .unwrap();
    let record = parse_unique_json(&decision_json).expect("exactly one valid decision record");
    let carriers = read_establish_records(&establish);
    assert_eq!(carriers.len(), 1);
    let expected_outcome = if client_lists {
        "not_performed"
    } else {
        "complete"
    };
    assert_eq!(carriers[0]["run_outcome"], expected_outcome);
    assert_eq!(reply["id"], DEPLOY_KEY_CALL_ID);
    if allowed {
        assert_eq!(record["decision"], "allow", "{reply}");
        assert_eq!(reply["result"]["content"][0]["text"], "forwarded-ok");
        assert_eq!(
            methods.lines().collect::<Vec<_>>(),
            ["tools/list", "tools/call"]
        );
    } else {
        assert_eq!(record["decision"], "deny");
        assert_eq!(
            reply["error"]["data"]["reason"],
            "manifest_current_observation_incomplete"
        );
        assert_eq!(methods.lines().collect::<Vec<_>>(), ["tools/list"]);
    }
}

#[test]
fn complete_client_page_allows_without_discovery() {
    check_modern_call("modern_complete", true, true);
}

#[test]
fn direct_call_observes_a_private_modern_page_before_forwarding() {
    check_modern_call("modern_complete", false, true);
}

#[test]
fn incomplete_client_page_denies_without_a_private_retry() {
    check_modern_call("modern_incomplete", true, false);
}

#[test]
fn legacy_call_cannot_use_an_observation_made_for_a_modern_request() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("methods.log");
    let policy = write_file(dir.path(), "policy.yaml", ALLOW_ACME);
    let mut conn = Conn::attach(spawn_enforce(
        &log,
        &policy,
        &approved_baseline_path(),
        "modern_complete",
    ));
    conn.send(json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{"_meta":metadata()}}));
    let list = conn.read_response();
    assert_eq!(list["result"]["resultType"], "complete");
    conn.send(deploy_key_call());
    let reply = conn.read_response();
    conn.shutdown();
    assert_eq!(
        reply["error"]["data"]["reason"],
        "manifest_current_observation_incomplete"
    );
    assert_eq!(
        std::fs::read_to_string(log)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["tools/list"]
    );
}

#[test]
fn explicit_legacy_revision_uses_the_legacy_catalogue() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("methods.log");
    let policy = write_file(dir.path(), "policy.yaml", ALLOW_ACME);
    let mut conn = Conn::attach(spawn_enforce(
        &log,
        &policy,
        &approved_baseline_path(),
        "p60a",
    ));
    let legacy = json!({"io.modelcontextprotocol/protocolVersion": "2025-11-25"});
    conn.send(json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{"_meta":legacy}}));
    assert!(conn.read_response()["result"]["tools"].is_array());
    let mut call = deploy_key_call();
    call["params"]["_meta"] = legacy;
    conn.send(call);
    assert_eq!(
        conn.read_response()["result"]["content"][0]["text"],
        "forwarded-ok"
    );
    conn.shutdown();
    assert_eq!(
        std::fs::read_to_string(log)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["tools/list", "tools/call"]
    );
}

#[test]
fn private_modern_observation_reaches_the_tool_on_page_two() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("methods.log");
    let policy = write_file(dir.path(), "policy.yaml", ALLOW_ACME);
    let mut conn = Conn::attach(spawn_enforce(
        &log,
        &policy,
        &approved_baseline_path(),
        "modern_paginated",
    ));
    let mut call = deploy_key_call();
    call["params"]["_meta"] = metadata();
    conn.send(call);
    assert_eq!(
        conn.read_response()["result"]["content"][0]["text"],
        "forwarded-ok"
    );
    conn.shutdown();
    assert_eq!(
        std::fs::read_to_string(log)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["tools/list", "tools/list", "tools/call"]
    );
}

#[test]
fn revision_change_between_pages_leaves_the_catalogue_incomplete() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("methods.log");
    let policy = write_file(dir.path(), "policy.yaml", ALLOW_ACME);
    let mut conn = Conn::attach(spawn_enforce(
        &log,
        &policy,
        &approved_baseline_path(),
        "modern_paginated",
    ));
    conn.send(json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"_meta":metadata()}}));
    assert_eq!(conn.read_response()["result"]["nextCursor"], "next");
    conn.send(json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{"cursor":"next"}}));
    assert_eq!(
        conn.read_response()["result"]["tools"][0]["name"],
        "github.add_deploy_key"
    );
    conn.send(deploy_key_call());
    assert_eq!(
        conn.read_response()["error"]["data"]["reason"],
        "manifest_current_observation_incomplete"
    );
    conn.shutdown();
    assert_eq!(
        std::fs::read_to_string(log)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        ["tools/list", "tools/list"]
    );
}
