//! MCP 2026-07-28 on the built `assay-mcp-server` binary over stdio (#2483 slice B).
//!
//! Every test here drives the shipped binary, not the adapter in process: adapter tests are not
//! wire proof. Each modern answer is compared with the legacy answer to the same call, so the
//! tests show the same tool surface in a second era rather than only that a result arrives.

use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const MODERN: &str = "2026-07-28";
const LATEST_LEGACY: &str = "2025-11-25";
const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const CLIENT_INFO_KEY: &str = "io.modelcontextprotocol/clientInfo";
const CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";
const SERVER_INFO_KEY: &str = "io.modelcontextprotocol/serverInfo";

/// The six tools a release advertises, in the order `tools/list` gives them.
const RELEASE_TOOLS: [&str; 6] = [
    "assay_check_args",
    "assay_check_sequence",
    "assay_policy_decide",
    "assay_check_coverage",
    "assay_explain_trace",
    "assay_server_identity",
];

fn policy_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/mcp")
}

/// One server process, one line per request, every stdout line parsed.
fn session(requests: &[Value]) -> Vec<Value> {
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
    let mut child = command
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
    let output = child.wait_with_output().expect("wait for server");
    assert!(
        output.status.success(),
        "server failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let lines: Vec<Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).expect("JSON-RPC response line"))
        .collect();
    assert_eq!(
        lines.len(),
        requests.len(),
        "one response per request: {lines:?}"
    );
    lines
}

fn modern_meta() -> Value {
    json!({
        VERSION_KEY: MODERN,
        CLIENT_INFO_KEY: {"name": "stdio-wire-test", "version": "1.0"},
        CAPABILITIES_KEY: {}
    })
}

fn modern(id: u64, method: &str, extra: Value) -> Value {
    let mut params = json!({ "_meta": modern_meta() });
    if let Some(object) = extra.as_object() {
        for (key, value) in object {
            params[key] = value.clone();
        }
    }
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn legacy(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn initialize(id: u64) -> Value {
    legacy(
        id,
        "initialize",
        json!({
            "protocolVersion": LATEST_LEGACY,
            "capabilities": {},
            "clientInfo": {"name": "stdio-wire-test", "version": "1.0"}
        }),
    )
}

/// Arguments for each release tool against the fixture policies.
fn tool_arguments(name: &str) -> Value {
    match name {
        "assay_check_args" => {
            json!({"tool": "discount_tool", "arguments": {"percent": 10}, "policy": "policy.yaml"})
        }
        "assay_check_sequence" => {
            json!({"history": [], "next_tool": "action", "policy": "sequence_policy.yaml"})
        }
        "assay_policy_decide" => {
            json!({"tool": "dangerous_tool_suffix", "policy": "blocklist_policy.yaml"})
        }
        "assay_check_coverage" => {
            json!({"policy": "policy.yaml", "traces": [{"tools": ["discount_tool"]}]})
        }
        "assay_explain_trace" => {
            json!({"policy": "policy.yaml", "trace": [{"tool": "discount_tool"}]})
        }
        "assay_server_identity" => json!({}),
        other => panic!("no fixture arguments for {other}"),
    }
}

fn server_info() -> Value {
    json!({"name": "assay-mcp-server", "version": env!("CARGO_PKG_VERSION")})
}

fn result_of<'a>(response: &'a Value, what: &str) -> &'a Value {
    assert!(
        response.get("error").is_none(),
        "{what}: expected a result, got {response}"
    );
    response
        .get("result")
        .unwrap_or_else(|| panic!("{what}: no result in {response}"))
}

/// A modern result names this server under `_meta` and states that it is complete.
fn assert_modern_result(result: &Value, what: &str) {
    assert_eq!(result["resultType"], "complete", "{what}: {result}");
    assert_eq!(
        result["_meta"][SERVER_INFO_KEY],
        server_info(),
        "{what}: {result}"
    );
}

/// The cache policy recorded for #2483: nothing is cached across requests or principals.
fn assert_initial_cache_policy(result: &Value, what: &str) {
    assert_eq!(result["ttlMs"], 0, "{what}: {result}");
    assert_eq!(result["cacheScope"], "private", "{what}: {result}");
}

/// The result without the members only the modern era adds.
fn without_era_members(result: &Value) -> Value {
    let mut stripped = result.clone();
    let object = stripped.as_object_mut().expect("result object");
    object.remove("resultType");
    object.remove("_meta");
    object.remove("ttlMs");
    object.remove("cacheScope");
    stripped
}

#[test]
fn modern_discover_offers_2026_07_28_on_the_built_binary() {
    let responses = session(&[modern(1, "server/discover", json!({}))]);
    assert_eq!(responses[0]["id"], 1);
    let result = result_of(&responses[0], "server/discover");
    assert_modern_result(result, "server/discover");
    assert_initial_cache_policy(result, "server/discover");
    assert_eq!(result["supportedVersions"], json!([MODERN]));
    assert_eq!(result["capabilities"], json!({"tools": {}}));
}

#[test]
fn modern_tools_list_is_the_legacy_list_in_the_same_order() {
    let responses = session(&[
        initialize(1),
        legacy(2, "tools/list", json!({})),
        modern(3, "tools/list", json!({})),
    ]);
    let legacy_list = result_of(&responses[1], "legacy tools/list");
    let modern_list = result_of(&responses[2], "modern tools/list");
    assert_modern_result(modern_list, "modern tools/list");
    assert_initial_cache_policy(modern_list, "modern tools/list");

    let names: Vec<&str> = modern_list["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .map(|tool| tool["name"].as_str().expect("tool name"))
        .collect();
    assert_eq!(names, RELEASE_TOOLS);
    assert_eq!(modern_list["tools"], legacy_list["tools"]);
}

#[test]
fn every_release_tool_answers_on_the_modern_wire_as_on_the_legacy_wire() {
    let mut requests = vec![initialize(1)];
    for (offset, name) in RELEASE_TOOLS.iter().enumerate() {
        let params = json!({"name": name, "arguments": tool_arguments(name)});
        requests.push(legacy(10 + offset as u64, "tools/call", params.clone()));
        requests.push(modern(20 + offset as u64, "tools/call", params));
    }
    let responses = session(&requests);
    for (offset, name) in RELEASE_TOOLS.iter().enumerate() {
        let legacy_response = &responses[1 + 2 * offset];
        let modern_response = &responses[2 + 2 * offset];
        assert_eq!(legacy_response["id"], 10 + offset as u64);
        assert_eq!(modern_response["id"], 20 + offset as u64);
        let legacy_result = result_of(legacy_response, name);
        let modern_result = result_of(modern_response, name);
        assert_modern_result(modern_result, name);
        assert_eq!(
            without_era_members(modern_result),
            *legacy_result,
            "{name}: the modern call must carry the legacy call's result"
        );
    }
}

#[test]
fn legacy_and_modern_requests_interleave_in_one_process() {
    let call = json!({"name": "assay_check_args", "arguments": tool_arguments("assay_check_args")});
    let responses = session(&[
        initialize(1),
        modern(2, "tools/list", json!({})),
        legacy(3, "tools/list", json!({})),
        modern(4, "tools/call", call.clone()),
        legacy(5, "tools/call", call),
        modern(6, "server/discover", json!({})),
        legacy(7, "ping", json!({})),
    ]);
    for (index, response) in responses.iter().enumerate() {
        assert_eq!(response["id"], index as u64 + 1, "{response}");
    }
    assert_eq!(
        result_of(&responses[0], "initialize")["protocolVersion"],
        LATEST_LEGACY
    );
    for index in [1, 3, 5] {
        assert_modern_result(result_of(&responses[index], "modern"), "modern");
    }
    for index in [2, 4] {
        let result = result_of(&responses[index], "legacy");
        assert!(result.get("resultType").is_none(), "legacy: {result}");
        assert!(result.get("_meta").is_none(), "legacy: {result}");
    }
    assert_eq!(result_of(&responses[6], "ping"), &json!({}));
}

#[test]
fn the_modern_revision_refuses_what_it_removed_and_what_it_cannot_read() {
    let mut without_capabilities = modern(3, "server/discover", json!({}));
    without_capabilities["params"]["_meta"]
        .as_object_mut()
        .unwrap()
        .remove(CAPABILITIES_KEY);
    let mut unsupported_date = modern(4, "tools/list", json!({}));
    unsupported_date["params"]["_meta"][VERSION_KEY] = json!("2099-01-01");

    let responses = session(&[
        modern(1, "ping", json!({})),
        modern(2, "initialize", json!({})),
        without_capabilities,
        unsupported_date,
    ]);
    assert_eq!(responses[0]["error"]["code"], -32601, "{}", responses[0]);
    assert_eq!(responses[1]["error"]["code"], -32601, "{}", responses[1]);
    assert_eq!(responses[2]["error"]["code"], -32602, "{}", responses[2]);
    assert_eq!(responses[3]["error"]["code"], -32022, "{}", responses[3]);
    assert_eq!(responses[3]["error"]["data"]["requested"], "2099-01-01");
    assert_eq!(
        responses[3]["error"]["data"]["supported"],
        json!(["2024-11-05", "2025-06-18", LATEST_LEGACY, MODERN])
    );
}

#[test]
fn a_legacy_initialize_offering_the_modern_revision_still_negotiates_legacy() {
    let responses = session(&[legacy(
        1,
        "initialize",
        json!({
            "protocolVersion": MODERN,
            "capabilities": {},
            "clientInfo": {"name": "stdio-wire-test", "version": "1.0"}
        }),
    )]);
    let result = result_of(&responses[0], "initialize");
    assert_eq!(result["protocolVersion"], LATEST_LEGACY);
    assert!(result.get("_meta").is_none(), "{result}");
}

#[test]
fn a_discover_without_a_declared_revision_stays_method_not_found() {
    let responses = session(&[legacy(1, "server/discover", json!({}))]);
    assert_eq!(responses[0]["error"]["code"], -32601, "{}", responses[0]);
}
