use assay_core::mcp::modern_wire::{
    validate_request_metadata, MODERN_PROTOCOL_VERSION as MODELED_PROTOCOL_VERSION,
};
use serde_json::Value;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

const LATEST_LEGACY_VERSION: &str = "2025-11-25";
const CURSOR_INTERMEDIATE_VERSION: &str = "2025-06-18";

/// Independent of the negotiation table so deleting a row fails this set comparison.
const EXPECTED_ECHOED_REVISIONS: &[&str] = &["2024-11-05", "2025-06-18", "2025-11-25"];

/// Every revision the server serves: the handshake revisions it echoes, then 2026-07-28, which
/// has no handshake and is served per request (#2483 slice B). Written out, not read from the
/// production constant, so a revision dropped from either arm fails a comparison.
const EXPECTED_SUPPORTED_REVISIONS: &[&str] =
    &["2024-11-05", "2025-06-18", "2025-11-25", "2026-07-28"];

const PRODUCTION_TOOL_NAMES: &[&str] = &[
    "assay_check_args",
    "assay_check_sequence",
    "assay_policy_decide",
    "assay_check_coverage",
    "assay_explain_trace",
    "assay_server_identity",
];

/// `MODERN_PROTOCOL_VERSION` shipped public in `assay-mcp-server` 5.0.0, so removing it or
/// narrowing it to private breaks a published API at an unchanged crate version.
///
/// This lives in an integration test because that compiles as a separate crate: a unit test
/// inside `server.rs` still sees the item after a `pub` is dropped, so it could not fail on the
/// visibility half of the contract. The constant now names a revision the server serves, so it is
/// no longer deprecated.
#[test]
fn modern_protocol_version_stays_publicly_reachable() {
    assert_eq!(
        assay_mcp_server::server::MODERN_PROTOCOL_VERSION,
        "2026-07-28"
    );
}

fn policy_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/mcp")
}

fn clean_command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_assay-mcp-server"));
    for (name, _) in std::env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("ASSAY_AUTH_")
        {
            command.env_remove(name);
        }
    }
    command
}

fn run_session(requests: &[Value]) -> Output {
    let mut child = clean_command()
        .arg("--policy-root")
        .arg(policy_root())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn assay-mcp-server");

    {
        let mut stdin = child.stdin.take().expect("child stdin");
        for request in requests {
            writeln!(stdin, "{request}").expect("write JSON-RPC request");
        }
    }

    child.wait_with_output().expect("wait for server")
}

fn responses(output: &Output) -> Vec<Value> {
    assert!(
        output.status.success(),
        "server failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).expect("JSON-RPC response"))
        .collect()
}

fn initialize_request(protocol_version: Value, id: u64) -> Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "initialize",
        "params": {
            "protocolVersion": protocol_version,
            "capabilities": {},
            "clientInfo": {"name": "contract-test", "version": "1.0"}
        }
    })
}

fn tools_list_request(id: u64) -> Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/list",
        "params": {}
    })
}

fn tool_names(response: &Value) -> Vec<&str> {
    response["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .map(|tool| tool["name"].as_str().expect("tool name"))
        .collect()
}

#[test]
fn supported_legacy_versions_are_echoed_exactly() {
    for version in EXPECTED_ECHOED_REVISIONS {
        let output = run_session(&[initialize_request(Value::String(version.to_string()), 1)]);
        let response = responses(&output).pop().expect("initialize response");
        assert_eq!(
            response["result"]["protocolVersion"].as_str(),
            Some(*version),
            "supported legacy version must be echoed"
        );
    }
}

#[test]
fn unsupported_versions_negotiate_to_the_latest_legacy_revision() {
    for requested in ["2026-07-28", "future-version"] {
        let output = run_session(&[initialize_request(Value::String(requested.to_string()), 1)]);
        let response = responses(&output).pop().expect("initialize response");
        assert_eq!(
            response["result"]["protocolVersion"].as_str(),
            Some(LATEST_LEGACY_VERSION),
            "unsupported input must not become an advertised protocol version"
        );
    }
}

#[test]
fn missing_or_non_string_protocol_version_is_value_free_invalid_params() {
    let secret = "protocol-version-value-must-not-be-echoed";
    let requests = [
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "capabilities": {},
                "clientInfo": {"name": "contract-test", "version": "1.0"}
            }
        }),
        initialize_request(serde_json::json!({"secret": secret}), 2),
    ];

    let output = run_session(&requests);
    let parsed = responses(&output);
    assert_eq!(parsed.len(), 2);
    for response in parsed {
        assert_eq!(response["error"]["code"].as_i64(), Some(-32602));
        assert_eq!(
            response["error"]["message"].as_str(),
            Some("Invalid initialize params: expected the required legacy MCP fields")
        );
        assert!(response.get("result").is_none());
    }

    let rendered = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !rendered.contains(secret),
        "invalid input value leaked into protocol output or logs"
    );
}

#[test]
fn incomplete_initialize_shape_is_value_free_invalid_params() {
    let secret = "malformed-initialize-value-must-not-be-echoed";
    let requests = [
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": LATEST_LEGACY_VERSION,
                "clientInfo": {"name": "contract-test", "version": "1.0"}
            }
        }),
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "initialize",
            "params": {
                "protocolVersion": LATEST_LEGACY_VERSION,
                "capabilities": [],
                "clientInfo": {"name": "contract-test", "version": "1.0"}
            }
        }),
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "initialize",
            "params": {
                "protocolVersion": LATEST_LEGACY_VERSION,
                "capabilities": {},
                "clientInfo": {"name": secret}
            }
        }),
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "initialize",
            "params": {
                "protocolVersion": LATEST_LEGACY_VERSION,
                "capabilities": {},
                "clientInfo": secret
            }
        }),
    ];

    let output = run_session(&requests);
    let parsed = responses(&output);
    assert_eq!(parsed.len(), requests.len());
    for response in parsed {
        assert_eq!(response["error"]["code"].as_i64(), Some(-32602));
        assert_eq!(
            response["error"]["message"].as_str(),
            Some("Invalid initialize params: expected the required legacy MCP fields")
        );
        assert!(response.get("result").is_none());
    }

    let rendered = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !rendered.contains(secret),
        "invalid input value leaked into protocol output or logs"
    );
}

#[test]
fn discovery_is_an_explicit_legacy_fallback_signal() {
    let request = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "server/discover",
        "params": {}
    });
    let output = run_session(&[request]);
    let response = responses(&output).pop().expect("discover response");
    assert_eq!(response["error"]["code"].as_i64(), Some(-32601));
    assert_eq!(response["error"]["message"], "Method not found");
    assert!(response.get("result").is_none());
}

fn ping_request(id: Value, params: Option<Value>) -> Value {
    let mut request = serde_json::json!({"jsonrpc": "2.0", "id": id, "method": "ping"});
    if let Some(params) = params {
        request["params"] = params;
    }
    request
}

/// `basic/utilities/ping` in every revision this server advertises: "The receiver MUST respond
/// promptly with an empty response". The whole response is compared, so a result that carries
/// anything, or an error next to it, fails as surely as `-32601` does.
///
/// Ping has no handshake precondition, so it is asked before `initialize` and after each
/// advertised one. A params object may only carry `_meta`; one that declares a supported
/// revision is still answered.
#[test]
fn ping_is_answered_with_an_empty_result_in_every_advertised_revision() {
    let mut requests = vec![ping_request(serde_json::json!(1), None)];
    let mut expected_ids = vec![serde_json::json!(1)];
    for (index, version) in EXPECTED_ECHOED_REVISIONS.iter().enumerate() {
        let base = 10 * (index as u64 + 1);
        requests.push(initialize_request(Value::String(version.to_string()), base));
        requests.push(ping_request(
            serde_json::json!(format!("ping-{version}")),
            Some(serde_json::json!({})),
        ));
        expected_ids.push(serde_json::json!(format!("ping-{version}")));
        requests.push(ping_request(
            serde_json::json!(base + 1),
            Some(serde_json::json!({
                "_meta": { "io.modelcontextprotocol/protocolVersion": version }
            })),
        ));
        expected_ids.push(serde_json::json!(base + 1));
    }

    let parsed = responses(&run_session(&requests));
    let pings: Vec<&Value> = parsed
        .iter()
        .filter(|response| {
            response
                .get("result")
                .and_then(|r| r.get("protocolVersion"))
                .is_none()
        })
        .collect();
    assert_eq!(
        pings.len(),
        expected_ids.len(),
        "one response per ping: {parsed:?}"
    );
    for (response, id) in pings.into_iter().zip(expected_ids) {
        assert_eq!(
            response,
            &serde_json::json!({"jsonrpc": "2.0", "id": id, "result": {}}),
            "ping must be answered with exactly an empty result"
        );
    }
}

/// Controls for the ping answer: the revision gate still runs first, and a ping notification
/// (no `id`) is still not answered. Both held before ping was answered; they pin that answering
/// it did not move the arm ahead of either rule.
#[test]
fn ping_keeps_the_revision_gate_and_the_notification_rule() {
    let requests = [
        serde_json::json!({"jsonrpc": "2.0", "method": "ping"}),
        ping_request(
            serde_json::json!(2),
            Some(serde_json::json!({
                "_meta": { "io.modelcontextprotocol/protocolVersion": "2099-01-01" }
            })),
        ),
    ];
    let parsed = responses(&run_session(&requests));
    assert_eq!(
        parsed.len(),
        1,
        "a ping notification must stay silent: {parsed:?}"
    );
    assert_eq!(parsed[0]["id"], 2);
    assert_eq!(parsed[0]["error"]["code"].as_i64(), Some(-32022));
    assert!(parsed[0].get("result").is_none());
}

/// 2026-07-28 requires the client's capabilities in every request's `_meta`. A request declaring
/// the revision without them is invalid params, not served and not refused as an unknown version.
#[test]
fn a_modern_revision_claim_without_client_capabilities_is_invalid_params() {
    let request = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/list",
        "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } }
    });
    let output = run_session(&[request]);
    let response = responses(&output).pop().expect("tools/list response");
    assert_eq!(response["error"]["code"].as_i64(), Some(-32602));
    assert!(response.get("result").is_none());
}

/// The wire model in assay-core and the server agree: a request the model validates is one the
/// built binary serves, with the release tool list.
#[test]
fn the_modeled_revision_is_validated_and_served() {
    let request = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/list",
        "params": {
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": MODELED_PROTOCOL_VERSION,
                "io.modelcontextprotocol/clientCapabilities": {}
            }
        }
    });
    assert_eq!(validate_request_metadata(&request), Ok(()));
    assert!(!EXPECTED_ECHOED_REVISIONS.contains(&MODELED_PROTOCOL_VERSION));
    assert!(EXPECTED_SUPPORTED_REVISIONS.contains(&MODELED_PROTOCOL_VERSION));

    let response = responses(&run_session(&[request]))
        .pop()
        .expect("tools/list response");
    assert!(response.get("error").is_none(), "{response}");
    let names: Vec<&str> = response["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["name"].as_str().expect("name"))
        .collect();
    assert_eq!(names, PRODUCTION_TOOL_NAMES);
}

/// A revision this server does not implement is refused by name, with the set it does implement.
///
/// Not served on a best-effort basis, which is the silent behaviour the 2026-07-28 spec replaced,
/// and not a bare error either -- the `data` is what lets a client fall forward without a second
/// round trip.
#[test]
fn an_unimplemented_revision_is_refused_with_the_supported_set() {
    let request = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/list",
        "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": "2099-01-01" } }
    });
    let output = run_session(&[request]);
    let response = responses(&output).pop().expect("response");
    assert_eq!(response["error"]["code"].as_i64(), Some(-32022));
    assert_eq!(response["error"]["data"]["requested"], "2099-01-01");
    let supported = response["error"]["data"]["supported"]
        .as_array()
        .expect("supported set");
    assert!(supported.iter().any(|v| v == "2024-11-05"));
    assert!(supported.iter().any(|v| v == LATEST_LEGACY_VERSION));
    assert!(supported.iter().any(|v| v == "2026-07-28"));
    assert!(response.get("result").is_none());
}

#[test]
fn every_supported_legacy_revision_is_accepted_in_request_metadata() {
    for version in EXPECTED_ECHOED_REVISIONS {
        let request = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/list",
            "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": version } }
        });
        let output = run_session(&[request]);
        let response = responses(&output).pop().expect("response");
        assert!(
            response.get("error").is_none(),
            "supported legacy revision {version} was refused: {response}"
        );
    }
}

#[test]
fn a_dual_era_client_can_fall_back_to_the_legacy_handshake() {
    let requests = [
        serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "server/discover", "params": {}
        }),
        initialize_request(Value::String(LATEST_LEGACY_VERSION.to_string()), 2),
    ];
    let output = run_session(&requests);
    let responses = responses(&output);
    assert_eq!(responses[0]["error"]["code"].as_i64(), Some(-32601));
    assert_eq!(
        responses[1]["result"]["protocolVersion"],
        LATEST_LEGACY_VERSION
    );
}

#[test]
fn latest_legacy_handshake_preserves_tools_list_and_call() {
    let requests = [
        initialize_request(Value::String(LATEST_LEGACY_VERSION.to_string()), 1),
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        }),
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "assay_check_args",
                "arguments": {
                    "tool": "discount_tool",
                    "arguments": {"percent": 10},
                    "policy": "policy.yaml"
                }
            }
        }),
    ];

    let output = run_session(&requests);
    let parsed = responses(&output);
    assert_eq!(parsed.len(), 3);
    assert_eq!(
        parsed[0]["result"]["protocolVersion"].as_str(),
        Some(LATEST_LEGACY_VERSION)
    );
    assert!(parsed[1]["result"]["tools"].is_array());
    assert_eq!(parsed[2]["result"]["isError"].as_bool(), Some(false));
}

#[test]
fn cursor_intermediate_revision_echoes_and_lists_production_tools() {
    let requests = [
        initialize_request(Value::String(CURSOR_INTERMEDIATE_VERSION.to_string()), 1),
        tools_list_request(2),
    ];
    let parsed = responses(&run_session(&requests));
    assert_eq!(parsed.len(), 2);
    assert_eq!(
        parsed[0]["result"]["protocolVersion"].as_str(),
        Some(CURSOR_INTERMEDIATE_VERSION),
        "2025-06-18 must be echoed exactly"
    );
    assert_eq!(tool_names(&parsed[1]), PRODUCTION_TOOL_NAMES);
}

#[test]
fn negotiation_table_echoes_supported_set_and_falls_back_for_unknown_modern() {
    let rows = [
        ("2024-11-05", "2024-11-05"),
        ("2025-06-18", "2025-06-18"),
        ("2025-11-25", "2025-11-25"),
        ("2026-07-28", LATEST_LEGACY_VERSION),
    ];

    let mut echoed = Vec::new();
    for (requested, expected) in rows {
        let output = run_session(&[initialize_request(Value::String(requested.to_string()), 1)]);
        let response = responses(&output).pop().expect("initialize response");
        let got = response["result"]["protocolVersion"]
            .as_str()
            .expect("protocolVersion");
        assert_eq!(got, expected, "requested {requested}");
        if got == requested {
            echoed.push(requested);
        }
    }
    assert_eq!(
        echoed.as_slice(),
        EXPECTED_ECHOED_REVISIONS,
        "table rows that echo must match the independent expected set"
    );

    let refuse = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/list",
        "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": "2099-01-01" } }
    });
    let refused = responses(&run_session(&[refuse]))
        .pop()
        .expect("unsupported revision response");
    assert_eq!(refused["error"]["code"].as_i64(), Some(-32022));
    assert_eq!(
        refused["error"]["data"]["supported"],
        serde_json::json!(EXPECTED_SUPPORTED_REVISIONS),
        "-32022 data.supported must equal the revisions that echo, then 2026-07-28"
    );
}
