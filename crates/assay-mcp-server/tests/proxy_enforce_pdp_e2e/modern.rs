use crate::support::*;
use serde_json::{json, Value};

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
    let records = std::fs::read_to_string(decisions).unwrap();
    let record: Value = serde_json::from_str(&records).unwrap();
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
