use crate::config::ServerConfig;
use crate::tools::{self};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::time::timeout;

static RID: AtomicU64 = AtomicU64::new(1);
const INVALID_INITIALIZE_PARAMS: &str =
    "Invalid initialize params: expected the required legacy MCP fields";

/// The messages the fail-closed tool path puts on the wire.
///
/// Named so the claims-boundary guard reads the value that ships. Inline literals at the call
/// sites would have left the guard asserting over its own copies, which is a neighbouring
/// property: the shipped message could gain a status claim while the test stayed green.
const TOOL_EXECUTION_FAILED: &str = "Tool execution failed";
const TOOL_EXECUTION_TIMED_OUT: &str = "Tool execution timed out";

fn fail_closed_tool_result(code: &'static str, message: &'static str) -> Result<Value> {
    tools::ToolError::new(code, message).result()
}

fn classify_tool_result(result: &Value) -> (bool, bool, bool) {
    let has_error = result.get("error").is_some();
    let explicit_allowed = result.get("allowed").and_then(Value::as_bool);
    let allowed = explicit_allowed.unwrap_or(false);
    let is_error = has_error || explicit_allowed == Some(false);
    (allowed, is_error, has_error)
}

/// A fresh request id for diagnostics: `r-000001`, `r-000002`, ...
pub(crate) fn next_rid() -> String {
    let n = RID.fetch_add(1, Ordering::Relaxed);
    format!("r-{n:06}")
}

/// MCP revision `2026-07-28`, served statelessly by [`crate::modern_adapter`].
///
/// A request that declares this revision in `_meta["io.modelcontextprotocol/protocolVersion"]`
/// is routed to that arm by [`handle_line`]; every other request keeps the legacy dispatch.
pub const MODERN_PROTOCOL_VERSION: &str = "2026-07-28";

/// `UnsupportedProtocolVersionError`, per the 2026-07-28 versioning spec.
pub const ERROR_UNSUPPORTED_PROTOCOL_VERSION: i32 = -32022;

/// JSON-RPC `Method not found`. A `server/discover` that declares no revision is a legacy
/// request, and legacy has no such method, so it answers this code.
pub const ERROR_METHOD_NOT_FOUND: i32 = -32601;

/// JSON-RPC `Invalid Request`: the line is a request, but not a JSON-RPC 2.0 one.
const ERROR_INVALID_REQUEST: i32 = -32600;

/// JSON-RPC `Invalid params`.
const ERROR_INVALID_PARAMS: i32 = -32602;

/// The only `jsonrpc` member value JSON-RPC 2.0 allows (§4: "MUST be exactly \"2.0\"").
const JSONRPC_VERSION: &str = "2.0";

/// `error.data.kind` for a request whose declared revision cannot be read: a `params` or
/// `params._meta` that is not an object, or a version that is not a calendar-date string.
const DATA_KIND_MALFORMED_REQUEST_METADATA: &str = "malformed_request_metadata";

/// Every protocol revision this server accepts on the public wire, oldest to newest: the three
/// handshake-era revisions and [`MODERN_PROTOCOL_VERSION`]. A `-32022` refusal lists exactly
/// this set as `supported`.
pub const ACCEPTED_PROTOCOL_VERSIONS: &[&str] = &[
    LegacyProtocolVersion::V2024_11_05.as_str(),
    LegacyProtocolVersion::V2025_06_18.as_str(),
    LegacyProtocolVersion::V2025_11_25.as_str(),
    MODERN_PROTOCOL_VERSION,
];

/// Which arm serves a request, from the revision it declared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeclaredEra {
    /// No declared revision, or one of the handshake-era revisions.
    Legacy,
    /// [`MODERN_PROTOCOL_VERSION`]: served by [`crate::modern_adapter`].
    Modern,
}

/// Why a request was refused for the revision it declared, before any method ran.
#[derive(Debug)]
enum RevisionRefusal {
    /// A calendar-date revision this server does not implement: `-32022`.
    Unsupported(String),
    /// A declared revision that cannot be read: `-32602`.
    Unreadable,
}

impl RevisionRefusal {
    fn response(self, id: Option<Value>) -> JsonRpcResponse {
        match self {
            // The spec requires what was requested and what is supported, so a client can fall
            // forward without a second round trip. `requested` is at most a ten-byte date: the
            // reader retains nothing else.
            Self::Unsupported(requested) => JsonRpcResponse::error_with_data(
                id,
                ERROR_UNSUPPORTED_PROTOCOL_VERSION,
                "unsupported protocol version".to_string(),
                serde_json::json!({
                    "requested": requested,
                    "supported": ACCEPTED_PROTOCOL_VERSIONS,
                }),
            ),
            // Value-free: a fixed message and kind, nothing from the request.
            Self::Unreadable => JsonRpcResponse::error_with_data(
                id,
                ERROR_INVALID_PARAMS,
                "Invalid params".to_string(),
                serde_json::json!({ "kind": DATA_KIND_MALFORMED_REQUEST_METADATA }),
            ),
        }
    }
}

/// Read the revision a request declared: which arm serves it, or why neither may.
///
/// The reading is assay-core's, the same one the proxy applies to the same bytes, so the two
/// cannot disagree about what a request declared. `params` is the member exactly as it arrived:
/// `None` only when it was absent, so a `"params": null` reads as malformed, not as absent.
///
/// - Absent: legacy, as every request without `_meta` always was.
/// - Present and a handshake-era revision: legacy.
/// - Present and [`MODERN_PROTOCOL_VERSION`]: the modern arm.
/// - Present and any other date: `-32022`.
/// - Malformed (a `params` or `_meta` that is not an object, or a version that is not a
///   calendar-date string): `-32602`, and never served by either arm.
///
/// The stdio loop reads a planned `tools/call` through this same function to decide how to
/// finish its result, so the planning and the finishing cannot disagree about the era.
fn check_request_version(params: Option<&Value>) -> Result<DeclaredEra, RevisionRefusal> {
    use assay_core::mcp::{observe_request_params, RequestMetadata};

    match observe_request_params(params) {
        RequestMetadata::Absent => Ok(DeclaredEra::Legacy),
        RequestMetadata::Present(requested) => {
            if LegacyProtocolVersion::parse(&requested).is_some() {
                Ok(DeclaredEra::Legacy)
            } else if requested == MODERN_PROTOCOL_VERSION {
                Ok(DeclaredEra::Modern)
            } else {
                Err(RevisionRefusal::Unsupported(requested))
            }
        }
        // `Malformed`, and any reading a later assay-core adds: refused by both arms.
        _ => Err(RevisionRefusal::Unreadable),
    }
}

#[derive(Clone, Copy)]
enum LegacyProtocolVersion {
    V2024_11_05,
    V2025_06_18,
    V2025_11_25,
}

impl LegacyProtocolVersion {
    const LATEST: Self = Self::V2025_11_25;

    /// Every legacy revision this server implements, oldest to newest.
    const ALL: &[Self] = &[Self::V2024_11_05, Self::V2025_06_18, Self::V2025_11_25];

    fn parse(requested: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|version| version.as_str() == requested)
    }

    fn negotiate(params: Option<&Value>) -> Result<Self, ()> {
        let params = params.and_then(Value::as_object).ok_or(())?;
        let requested = params
            .get("protocolVersion")
            .and_then(Value::as_str)
            .ok_or(())?;
        params
            .get("capabilities")
            .and_then(Value::as_object)
            .ok_or(())?;
        let client_info = params
            .get("clientInfo")
            .and_then(Value::as_object)
            .ok_or(())?;
        client_info.get("name").and_then(Value::as_str).ok_or(())?;
        client_info
            .get("version")
            .and_then(Value::as_str)
            .ok_or(())?;

        Ok(Self::parse(requested).unwrap_or(Self::LATEST))
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::V2024_11_05 => "2024-11-05",
            Self::V2025_06_18 => "2025-06-18",
            Self::V2025_11_25 => "2025-11-25",
        }
    }
}

/// The `initialize` result this server returns on a successful legacy handshake.
///
/// Extracted so the claims boundary is testable rather than remembered. ADR-042 refuses
/// compliance and partnership claims; ADR-043 §2 extends that refusal from prose to what the
/// binary puts on the wire. This response previously carried a `meta` object asserting
/// `certified: true` and a `partner`, unconditionally, on every successful handshake including
/// sessions that had just failed authentication under the default permissive mode. Neither
/// literal carried a basis a reviewer could check, so neither is emitted.
///
/// Server-specific metadata, if it is ever needed, belongs under the protocol's reserved
/// `_meta` key with a non-reserved prefix such as `dev.assay/`; a bare `meta` object was never
/// part of the protocol.
fn initialize_result(protocol_version: LegacyProtocolVersion) -> Value {
    serde_json::json!({
        // MCP 2026-07-28 removed this handshake. Modern support requires server/discover and
        // per-request metadata; this legacy path deliberately advertises neither.
        "protocolVersion": protocol_version.as_str(),
        "capabilities": {
            "tools": {}
        },
        // One function shared with `assay_server_identity`, so the handshake and the tool
        // cannot report different identities.
        "serverInfo": tools::server_identity::server_info()
    })
}

/// A present `id` member — including `"id": null` — reads as `Some(..)`;
/// only an absent member (via `#[serde(default)]`) reads as `None`. A
/// `serde_json::Value` pre-parse would keep the last of duplicate members,
/// so the request is parsed in this one typed step to keep serde's
/// duplicate-member rejection.
fn deserialize_present_id<'de, D>(deserializer: D) -> Result<Option<Option<Value>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<Value>::deserialize(deserializer).map(Some)
}

/// A present `params` member, `null` included, reads as `Some(..)`; only an absent one reads as
/// `None`. Serde's `Option` would fold `"params": null` into `None`, and the revision reader would
/// then see an absent member where a malformed one arrived.
fn deserialize_present_params<'de, D>(deserializer: D) -> Result<Option<Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Value::deserialize(deserializer).map(Some)
}

#[derive(Debug, Serialize, Deserialize)]
struct JsonRpcRequest {
    jsonrpc: String,
    method: String,
    /// Absent `params` is `None`; `"params": null` is `Some(Value::Null)`.
    #[serde(default, deserialize_with = "deserialize_present_params")]
    params: Option<Value>,
    /// Absent `id` (a notification) is `None`; `"id": null` is `Some(None)`.
    #[serde(default, deserialize_with = "deserialize_present_id")]
    id: Option<Option<Value>>,
}

impl JsonRpcRequest {
    /// The id to put on the wire: absent and `null` both serialize as null,
    /// and the notification case never reaches a response site.
    fn response_id(&self) -> Option<Value> {
        self.id.clone().flatten()
    }
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<JsonRpcError>,
    id: Option<Value>,
}

#[derive(Debug, Serialize)]
struct JsonRpcError {
    code: i32,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
}

impl JsonRpcResponse {
    fn ok(id: Option<Value>, result: Value) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            result: Some(result),
            error: None,
            id,
        }
    }

    /// A JSON-RPC error carrying structured `data`.
    ///
    /// `UnsupportedProtocolVersionError` is only useful with it: the spec requires the requested
    /// and supported versions so a client can fall forward without a second round trip.
    fn error_with_data(id: Option<Value>, code: i32, message: String, data: Value) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            result: None,
            error: Some(JsonRpcError {
                code,
                message,
                data: Some(data),
            }),
            id,
        }
    }

    fn error(id: Option<Value>, code: i32, message: String) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            result: None,
            error: Some(JsonRpcError {
                code,
                message,
                data: None,
            }),
            id,
        }
    }
}

/// What one stdio line turns into before any tool runs.
///
/// Returned by [`handle_line`], the sync prefix of the server loop. The loop
/// itself matches on this, so the fuzzer and the server share one function
/// rather than two implementations of the same rule.
#[derive(Debug)]
pub enum LineOutcome {
    /// Write nothing to stdout (empty line, unparsable line, notification,
    /// or `notifications/initialized` with an id that passed both checks
    /// before dispatch).
    Silent,
    /// Write this single line to stdout. At most one per input line.
    Respond(String),
    /// A well-formed `tools/call` for a known tool: the loop must execute it
    /// asynchronously, through the one `tools/call` executor. Carries
    /// everything the async half needs. Boxed: the plan is an order of
    /// magnitude larger than the other variants.
    ExecuteTool(Box<ToolCallPlan>),
}

/// The async half of a `tools/call` line, planned by [`handle_line`].
#[derive(Debug)]
pub struct ToolCallPlan {
    /// The id the eventual response must echo (`None` serializes as null).
    pub response_id: Option<Value>,
    /// Validated tool name: a known tool, so the executor must not re-check membership.
    pub name: String,
    /// Validated arguments object (defaults to `{}` when absent).
    pub arguments: Value,
    /// Full params object; the executor reads `_meta.traceparent` from it.
    /// Always `Some`: `tools::classify_call_tool_params` rejects a missing
    /// params object, so a plan only exists past that gate.
    pub params: Option<Value>,
}

/// Largest fixed-shape response the line handler can emit above the input.
///
/// Every response template is fixed-size except the `-32022` refusal, which
/// echoes the requested version (a calendar date of ten bytes: the revision
/// reader retains nothing longer), and `tools/list`, which carries the
/// advertised tool surface. This ceiling covers that surface;
/// `tools_list_response_fits_the_fuzz_overhead` fails if the surface outgrows
/// it, so the bound cannot drift silently.
pub const MAX_RESPONSE_OVERHEAD_BYTES: usize = 64 * 1024;

/// Serialize one response line. Total over these shapes: `Value` has no
/// non-string map keys and JSON text cannot hold non-finite floats, and the
/// nesting depth of anything that reaches here is capped by serde_json's
/// parse recursion limit, so serializing cannot fail or overflow the stack.
fn respond_json(resp: JsonRpcResponse) -> String {
    serde_json::to_string(&resp).expect("JSON-RPC response serialization is total")
}

/// Handle one stdio line: the sync prefix of [`Server::run`]'s loop.
///
/// `line` is one `BufRead::lines` item, `max_msg_bytes` is
/// [`ServerConfig::max_msg_bytes`](crate::config::ServerConfig::max_msg_bytes),
/// and `rid` only labels tracing diagnostics. The return value is a pure
/// function of `(line, max_msg_bytes)`; the only other caller-observable
/// effect is tracing diagnostics, which the fuzz target runs without a
/// subscriber.
///
/// Order is load-bearing and mirrors the loop this was extracted from:
/// oversize refusal first (the id is unknown, so null), then empty, then the
/// single typed parse (which rejects duplicate members), then the
/// notification skip (absent `id`), then the `jsonrpc == "2.0"` check, then
/// the revision gate, then dispatch. Both checks after the skip answer every
/// method alike, `notifications/initialized` with an id included. The
/// revision gate also picks the arm: a request declaring
/// [`MODERN_PROTOCOL_VERSION`] is planned by [`crate::modern_adapter`], every
/// other served request by the legacy dispatch below.
pub fn handle_line(line: &str, max_msg_bytes: usize, rid: &str) -> LineOutcome {
    if line.len() > max_msg_bytes {
        tracing::warn!(
            target: "assay_mcp_server",
            event="limit_exceeded",
            rid=%rid,
            bytes_in=line.len(),
            max=max_msg_bytes
        );

        // Pre-parse: Request id is unknown, so JSON-RPC requires id null. This is a
        // transport refusal (-32000 server error), not CallToolResult / tool-domain
        // E_LIMIT_EXCEEDED, and must not reflect the rejected line.
        let resp = JsonRpcResponse::error_with_data(
            None,
            -32000,
            "Message too large".to_string(),
            serde_json::json!({
                "kind": "transport_limit",
                "limit": max_msg_bytes,
            }),
        );
        return LineOutcome::Respond(respond_json(resp));
    }

    if line.trim().is_empty() {
        return LineOutcome::Silent;
    }

    // Parse the line directly into the typed request: one parse, not
    // Value-then-from_value. The Value map keeps the last of
    // duplicate members while the typed parser rejects them, so the
    // two-step shape answered duplicate-member requests last-wins.
    let req: JsonRpcRequest = match serde_json::from_str(line) {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(
                event="json_parse_error",
                rid=%rid,
                error=%e
            );
            // Not a request: invalid JSON, a scalar/array line, or an
            // object that is not a valid request (missing member,
            // wrong type, duplicate member). All stay silent.
            return LineOutcome::Silent;
        }
    };

    // JSON-RPC 2.0 / MCP: a notification (no `id` member) MUST NOT be
    // answered, for any method, known or unknown. Presence of the key
    // decides, not its value: `"id": null` is `Some(None)` — a
    // request — and keeps its response.
    if req.id.is_none() {
        tracing::info!(event="notification_skipped", rid=%rid);
        return LineOutcome::Silent;
    }

    // JSON-RPC 2.0 §4: `jsonrpc` MUST be exactly "2.0". Checked here and nowhere else, so no
    // method and no protocol revision is reachable by a request naming another version. After
    // the notification skip, so a notification of any version stays silent.
    if req.jsonrpc != JSONRPC_VERSION {
        return LineOutcome::Respond(respond_json(JsonRpcResponse::error(
            req.response_id(),
            ERROR_INVALID_REQUEST,
            "Invalid Request".to_string(),
        )));
    }

    // Revision before dispatch. A revision this server does not implement is refused by name,
    // with the supported set in `data`, and one it cannot read is refused as invalid params,
    // rather than either being served as whatever the method happens to do -- which is the
    // silent best-effort the 2026-07-28 spec replaced.
    let era = match check_request_version(req.params.as_ref()) {
        Ok(era) => era,
        Err(refusal) => {
            return LineOutcome::Respond(respond_json(refusal.response(req.response_id())));
        }
    };

    // Dispatch. Destructured so the `tools/call` arm can move `params` into
    // the plan while the other arms only need the id.
    let JsonRpcRequest {
        method, params, id, ..
    } = req;
    let response_id = id.clone().flatten();
    if era == DeclaredEra::Modern {
        return plan_modern(&method, params, response_id);
    }
    match method.as_str() {
        "initialize" => match LegacyProtocolVersion::negotiate(params.as_ref()) {
            Ok(version) => LineOutcome::Respond(respond_json(JsonRpcResponse::ok(
                response_id,
                initialize_result(version),
            ))),
            Err(()) => LineOutcome::Respond(respond_json(JsonRpcResponse::error(
                response_id,
                ERROR_INVALID_PARAMS,
                INVALID_INITIALIZE_PARAMS.to_string(),
            ))),
        },
        "notifications/initialized" => {
            // Reached only with an `id` present: id-less lines exit at
            // the notification skip above. Staying silent here is
            // pre-existing (Slice C keeps request handling unchanged);
            // a later slice may answer `-32600`/`-32601` instead.
            tracing::info!(event="initialized", rid=%rid);
            LineOutcome::Silent
        }
        // `basic/utilities/ping` in every revision this server accepts: the receiver MUST answer
        // with an empty result. The arm sits past the notification skip and the revision gate,
        // so a ping notification stays silent and a ping declaring a revision this server does
        // not implement is refused like any other request.
        "ping" => LineOutcome::Respond(respond_json(JsonRpcResponse::ok(
            response_id,
            serde_json::json!({}),
        ))),
        "tools/list" => {
            let tool_list = tools::list_tools();
            LineOutcome::Respond(respond_json(JsonRpcResponse::ok(
                response_id,
                serde_json::json!({
                    "tools": tool_list
                }),
            )))
        }
        "tools/call" => match tools::classify_call_tool_params(params.as_ref()) {
            Err(fault) => LineOutcome::Respond(respond_json(JsonRpcResponse::error_with_data(
                response_id,
                fault.code(),
                fault.message().to_string(),
                fault.data(),
            ))),
            Ok(dispatch) => LineOutcome::ExecuteTool(Box::new(ToolCallPlan {
                response_id,
                name: dispatch.name,
                arguments: dispatch.arguments,
                params,
            })),
        },
        _ => LineOutcome::Respond(respond_json(JsonRpcResponse::error(
            response_id,
            ERROR_METHOD_NOT_FOUND,
            "Method not found".to_string(),
        ))),
    }
}

/// Plan a request that declared [`MODERN_PROTOCOL_VERSION`], through the modern arm's own
/// planner, and put its answer in the same response envelope the legacy arm uses.
fn plan_modern(method: &str, params: Option<Value>, response_id: Option<Value>) -> LineOutcome {
    use crate::modern_adapter::{plan, ModernPlan};

    match plan(method, params.as_ref()) {
        ModernPlan::Result(result) => {
            LineOutcome::Respond(respond_json(JsonRpcResponse::ok(response_id, result)))
        }
        ModernPlan::Error {
            code,
            message,
            data,
        } => {
            let response = match data {
                Some(data) => {
                    JsonRpcResponse::error_with_data(response_id, code, message.to_string(), data)
                }
                None => JsonRpcResponse::error(response_id, code, message.to_string()),
            };
            LineOutcome::Respond(respond_json(response))
        }
        ModernPlan::Call(dispatch) => LineOutcome::ExecuteTool(Box::new(ToolCallPlan {
            response_id,
            name: dispatch.name,
            arguments: dispatch.arguments,
            params,
        })),
    }
}

/// Finish a planned `tools/call`'s `CallToolResult` for the revision its request declared.
///
/// The era is read again from the plan's `params` with [`check_request_version`], the function
/// that planned it, so a plan from the modern arm cannot leave with a legacy result or the other
/// way round.
fn finish_tool_result(plan: &ToolCallPlan, result: Value) -> Value {
    match check_request_version(plan.params.as_ref()) {
        Ok(DeclaredEra::Modern) => crate::modern_adapter::complete_call(result),
        // A plan only exists past the revision gate, so a refusal cannot occur here; the legacy
        // result is the one the loop always sent.
        _ => result,
    }
}

/// Execute one planned `tools/call` and return its `CallToolResult`.
///
/// The one `tools/call` executor. The stdio loop runs every plan through it, and so does any
/// other protocol arm, so no arm can drop what it owns by keeping its own copy of the call path:
///
/// - the configured timeout (`ctx.cfg.timeout_ms`), failing closed with `E_TIMEOUT`, and a
///   handler failure, failing closed with `E_INTERNAL`;
/// - the `tool_decision` event for every policy tool, carrying the request's `_meta.traceparent`;
/// - the `CallToolResult` wrapping, with `structuredContent` mirroring a typed error.
///
/// `rid` labels the diagnostics and `bytes_in` is the size of the request line; both are only
/// logged. `Err` only when a fixed fail-closed payload cannot be built, which the stdio loop
/// treats as fatal, as it always has.
pub(crate) async fn execute_tool_call(
    ctx: &tools::ToolContext,
    plan: &ToolCallPlan,
    rid: &str,
    bytes_in: usize,
) -> Result<Value> {
    let ToolCallPlan {
        response_id,
        name,
        arguments,
        params,
    } = plan;
    let name = name.as_str();
    let args = arguments;

    let args_bytes = serde_json::to_vec(args).map(|b| b.len()).unwrap_or(0);

    let start = std::time::Instant::now();

    tracing::info!(
       event="tool_call_start",
       rid=%rid,
       rpc_id=?response_id,
       bytes_in=bytes_in,
       args_bytes=args_bytes,
    );

    // The identity tool reports the server's compile-time name and version. It reads no
    // policy and takes no policy decision, so it is neither metered as a policy check nor
    // projected as a tool decision below.
    let is_policy_check = name != tools::server_identity::TOOL_NAME;

    // Metered billing telemetry
    if is_policy_check {
        assay_metrics::usage::log_usage_event("policy_check", 1);
    }

    // Execute with timeout
    let fut = tools::handle_call(ctx, name, args);
    let result = match timeout(Duration::from_millis(ctx.cfg.timeout_ms), fut).await {
        Ok(Ok(value)) => value,
        Ok(Err(_error)) => {
            tracing::error!(
                event = "tool_execution_error",
                rid = %rid,
                rpc_id = ?response_id,
                duration_ms = start.elapsed().as_millis() as u64,
                code = "E_INTERNAL"
            );
            fail_closed_tool_result("E_INTERNAL", TOOL_EXECUTION_FAILED)?
        }
        Err(_) => {
            let dur = start.elapsed().as_millis() as u64;
            tracing::warn!(
               event="tool_call_timeout",
               rid=%rid,
               rpc_id=?response_id,
               duration_ms=dur,
               code="E_TIMEOUT"
            );
            fail_closed_tool_result("E_TIMEOUT", TOOL_EXECUTION_TIMED_OUT)?
        }
    };

    let dur = start.elapsed().as_millis() as u64;
    // Log outcome
    let (allowed, is_error, has_error) = classify_tool_result(&result);
    // `allowed` is a policy verdict; the identity tool takes none, so its transport log
    // omits the field instead of reporting a default `false`.
    let code = result
        .get("error")
        .map(|err| err.get("code").and_then(|v| v.as_str()).unwrap_or(""));
    match (code, is_policy_check) {
        (Some(code), true) => tracing::info!(
          event="tool_call_done",
          rid=%rid,
          rpc_id=?response_id,
          duration_ms=dur,
          outcome="app_error",
          allowed=allowed,
          code=code
        ),
        (Some(code), false) => tracing::info!(
          event="tool_call_done",
          rid=%rid,
          rpc_id=?response_id,
          duration_ms=dur,
          outcome="app_error",
          code=code
        ),
        (None, true) => tracing::info!(
          event="tool_call_done",
          rid=%rid,
          rpc_id=?response_id,
          duration_ms=dur,
          outcome="ok",
          allowed=allowed
        ),
        (None, false) => tracing::info!(
          event="tool_call_done",
          rid=%rid,
          rpc_id=?response_id,
          duration_ms=dur,
          outcome="ok"
        ),
    }

    // P57b: emit the observed tool decision (assay.tool_decision_surface.v0) as
    // its own structured event. Redaction and the asserted-vs-verified rule are
    // enforced inside build_decision; this site never has SaaS-verified evidence.
    if is_policy_check {
        use crate::tool_decision::{build_decision, observed_effect, ObservedCall};
        let (effect, status) = observed_effect(&result);
        let decision = build_decision(&ObservedCall {
            server_id: "mcp",
            tool_name: name,
            // Inspected transiently by the classifier to project named target
            // fields (hashed); never copied into the record verbatim.
            args,
            effect,
            status: &status,
            rule_id: None,
            // SEP-414 (MCP 2026-07-28): trace context travels in `_meta`.
            // Validation and basis typing happen inside build_decision.
            traceparent: crate::tool_decision::traceparent_from_params(
                params
                    .as_ref()
                    .expect("classify_call_tool_params accepted params"),
            ),
        });
        tracing::info!(
            event = "tool_decision",
            rid = %rid,
            rpc_id = ?response_id,
            decision = %serde_json::to_string(&decision).unwrap_or_default(),
        );
    }

    // MCP Compliance: wrap every tool outcome in CallToolResult.
    let json_text = serde_json::to_string_pretty(&result).unwrap_or_default();
    let mut mcp_result = serde_json::json!({
        "content": [{"type": "text", "text": json_text}],
        "isError": is_error
    });
    // Mirror the already-bounded ToolError value, not a second serializer.
    // A plain policy denial is isError too, but has no typed error to mirror.
    if has_error {
        mcp_result["structuredContent"] = result;
    }
    Ok(mcp_result)
}

pub struct Server;

use crate::cache::PolicyCaches;

impl Server {
    pub async fn run(policy_root: std::path::PathBuf, cfg: ServerConfig) -> Result<()> {
        crate::config::reject_unsupported_stdio_auth_env()?;

        let caches = PolicyCaches::new(cfg.cache_entries);

        // Canonicalize root once
        let policy_root_canon = std::fs::canonicalize(&policy_root)
            .map_err(|e| anyhow::anyhow!("invalid --policy-root: {e}"))?;
        anyhow::ensure!(
            policy_root_canon.is_dir(),
            "invalid --policy-root: not a directory: {}",
            policy_root.display()
        );

        let ctx = tools::ToolContext {
            policy_root,
            policy_root_canon,
            cfg: cfg.clone(),
            caches,
        };
        let stdin = io::stdin();
        let mut stdout = io::stdout();

        for line in stdin.lock().lines() {
            let line = line?;
            let rid = next_rid();

            // Sync prefix shared with the `mcp_jsonrpc` fuzz target: one
            // function plans the line, the loop only executes the plan.
            // At most one response per input line, by construction.
            let plan = match handle_line(&line, cfg.max_msg_bytes, &rid) {
                LineOutcome::Silent => continue,
                LineOutcome::Respond(resp_json) => {
                    writeln!(stdout, "{resp_json}")?;
                    stdout.flush()?;
                    continue;
                }
                LineOutcome::ExecuteTool(plan) => plan,
            };

            // A planned `tools/call` for a known tool. Envelope classification already
            // happened in `handle_line`; the executor runs the validated plan as it stands.
            let result = execute_tool_call(&ctx, &plan, &rid, line.len()).await?;
            let result = finish_tool_result(&plan, result);
            let ToolCallPlan { response_id, .. } = *plan;
            let resp = JsonRpcResponse::ok(response_id, result);

            // Send Response
            let resp_json = serde_json::to_string(&resp)?;
            writeln!(stdout, "{resp_json}")?;
            stdout.flush()?;
        }

        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod claims_boundary_tests {
    use super::{
        classify_tool_result, fail_closed_tool_result, initialize_result, LegacyProtocolVersion,
        TOOL_EXECUTION_FAILED, TOOL_EXECUTION_TIMED_OUT,
    };

    #[test]
    fn tool_result_classification_separates_decision_from_mcp_error() {
        for (result, expected) in [
            (serde_json::json!({"allowed": true}), (true, false, false)),
            (serde_json::json!({"allowed": false}), (false, true, false)),
            (
                serde_json::json!({"allowed": false, "error": {"code": "E_INTERNAL"}}),
                (false, true, true),
            ),
            // Defence: an error object without `allowed` is still an MCP error. Production
            // `ToolError::result` always sets both, so this row is the only independent
            // witness for the `has_error` arm.
            (
                serde_json::json!({"error": {"code": "E_INTERNAL"}}),
                (false, true, true),
            ),
            // Report tools return data rather than a policy decision. Preserve the existing
            // decision telemetry while keeping their successful MCP result non-error.
            (serde_json::json!({"report": {}}), (false, false, false)),
        ] {
            assert_eq!(classify_tool_result(&result), expected, "result: {result}");
        }
    }

    /// ADR-043 §2's closed set of forbidden public wire status claims, in one place (#2232).
    ///
    /// One list, one meaning: the single implementation lives in the test-only
    /// `crate::claims_backstop` module — the same file compiled into the
    /// binary's test build too — so both the lib tests and the binary-only
    /// enforcing-proxy tests call the same function over the same words. Adding
    /// a word there covers every surface that calls [`assert_no_unearned_status`].
    use crate::claims_backstop::assert_no_unearned_status;

    /// ADR-042 stop list, ADR-043 §2. The handshake must not assert a status the server cannot
    /// substantiate. Every accepted protocol version is checked, not just `LATEST`: each builds
    /// its own response, so checking one left the others unread.
    #[test]
    fn initialize_result_asserts_no_unearned_status() {
        for version in [
            LegacyProtocolVersion::V2024_11_05,
            LegacyProtocolVersion::V2025_06_18,
            LegacyProtocolVersion::V2025_11_25,
        ] {
            assert_no_unearned_status("initialize result", &initialize_result(version));
        }
    }

    #[test]
    fn server_identity_surfaces_assert_no_unearned_status() {
        assert_no_unearned_status(
            "assay_server_identity result",
            &crate::tools::server_identity::server_info(),
        );
        let entry = crate::tools::list_tools()
            .into_iter()
            .find(|tool| tool["name"] == "assay_server_identity")
            .expect("assay_server_identity is advertised");
        assert_no_unearned_status("assay_server_identity tools/list entry", &entry);
    }

    /// The deny path is Assay's own words reaching a client, and it was not covered by any claims
    /// assertion. Both call sites are checked by their real arguments rather than by a
    /// constructed sample, so the test reads what ships.
    #[test]
    fn fail_closed_tool_result_asserts_no_unearned_status() {
        for (code, message) in [
            ("E_INTERNAL", TOOL_EXECUTION_FAILED),
            ("E_TIMEOUT", TOOL_EXECUTION_TIMED_OUT),
        ] {
            let value = fail_closed_tool_result(code, message).expect("fail-closed result");
            assert_no_unearned_status("fail-closed tool result", &value);
        }
    }

    /// Pinning paths is not enough, because a claim can live in a *value* on a permitted
    /// path: `serverInfo.version: "0.4.0 (SOC 2 Type II attested)"` satisfies both the
    /// allowlist and the denylist, since "attested" is not one of the eight words. The
    /// response has four leaves, so pin all four. Anything asserted on the wire then has to
    /// pass through this test, and the denylist is left as a backstop for the case where
    /// someone updates a pinned value without thinking about what it claims.
    #[test]
    fn initialize_result_pins_every_value() {
        for (version, expected) in [
            (LegacyProtocolVersion::V2024_11_05, "2024-11-05"),
            (LegacyProtocolVersion::V2025_06_18, "2025-06-18"),
            (LegacyProtocolVersion::V2025_11_25, "2025-11-25"),
        ] {
            let value = initialize_result(version);
            assert_eq!(
                value.get("protocolVersion").and_then(|v| v.as_str()),
                Some(expected)
            );
            assert_eq!(
                value.get("capabilities"),
                Some(&serde_json::json!({"tools": {}}))
            );
            assert_eq!(
                value
                    .get("serverInfo")
                    .and_then(|s| s.get("name"))
                    .and_then(|v| v.as_str()),
                Some("assay-mcp-server")
            );
            // Derived, not asserted. The literal "0.4.0" was itself an unverifiable identity
            // claim: the crate has been on 3.x for a long time, so the wire was stating a
            // version no build ever produced.
            assert_eq!(
                value
                    .get("serverInfo")
                    .and_then(|s| s.get("version"))
                    .and_then(|v| v.as_str()),
                Some(env!("CARGO_PKG_VERSION"))
            );
        }
    }

    /// The bare `meta` key was never part of the protocol. If server metadata returns it
    /// belongs under the reserved `_meta` key with a non-reserved prefix.
    #[test]
    fn initialize_result_has_no_bare_meta_object() {
        let value = initialize_result(LegacyProtocolVersion::LATEST);
        let obj = value.as_object().expect("result is an object");
        assert!(!obj.contains_key("meta"), "bare `meta` key reintroduced");
    }

    /// A denylist alone only catches the words we thought of. The response surface is small
    /// and closed, so pin it: anything new on the wire has to be added here deliberately,
    /// which is the point at which someone has to justify its basis.
    ///
    /// The walk is recursive on purpose. Pinning only the top level would leave
    /// `serverInfo.vendorStatus` free to appear, which is the same defect one level down.
    #[test]
    fn initialize_result_surface_is_a_closed_set() {
        const PERMITTED: &[&str] = &[
            "protocolVersion",
            "capabilities",
            "capabilities.tools",
            "serverInfo",
            "serverInfo.name",
            "serverInfo.version",
        ];

        // Descends through arrays as well as objects. An array element is addressed as
        // `path[]` rather than `path[0]`, so the allowlist pins shape and not length: a
        // future `capabilities.tools: [{"newField": true}]` surfaces as
        // `capabilities.tools[].newField` and fails, instead of hiding inside a node the
        // walk never entered.
        fn walk(value: &serde_json::Value, prefix: &str, found: &mut Vec<String>) {
            match value {
                serde_json::Value::Object(obj) => {
                    for (key, child) in obj {
                        let path = if prefix.is_empty() {
                            key.clone()
                        } else {
                            format!("{prefix}.{key}")
                        };
                        found.push(path.clone());
                        walk(child, &path, found);
                    }
                }
                serde_json::Value::Array(items) => {
                    let path = format!("{prefix}[]");
                    for child in items {
                        walk(child, &path, found);
                    }
                }
                _ => {}
            }
        }

        let value = initialize_result(LegacyProtocolVersion::LATEST);
        let mut found = Vec::new();
        walk(&value, "", &mut found);

        for path in &found {
            assert!(
                PERMITTED.contains(&path.as_str()),
                "`{path}` was added to the initialize result without being declared here; \
                 add it to PERMITTED only once its basis is checkable (ADR-042, ADR-043 §2)"
            );
        }
        // Guard the guard: if the response shrinks, the allowlist must shrink with it, or it
        // stops describing what actually goes on the wire.
        for permitted in PERMITTED {
            assert!(
                found.iter().any(|p| p == permitted),
                "`{permitted}` is declared permitted but no longer emitted; prune it"
            );
        }
    }

    /// The accepted set is the legacy enum followed by the modern revision, and nothing else, so
    /// a `-32022` refusal's `supported` names exactly the revisions the two arms serve.
    #[test]
    fn accepted_protocol_versions_are_the_legacy_enum_then_the_modern_revision() {
        let mut expected: Vec<&str> = LegacyProtocolVersion::ALL
            .iter()
            .map(|version| version.as_str())
            .collect();
        expected.push(super::MODERN_PROTOCOL_VERSION);
        assert_eq!(expected, super::ACCEPTED_PROTOCOL_VERSIONS);
    }

    #[test]
    fn initialize_result_still_carries_the_fields_a_client_needs() {
        let value = initialize_result(LegacyProtocolVersion::LATEST);
        assert!(value.get("protocolVersion").is_some());
        assert!(value.get("capabilities").is_some());
        assert_eq!(
            value
                .get("serverInfo")
                .and_then(|s| s.get("name"))
                .and_then(|n| n.as_str()),
            Some("assay-mcp-server")
        );
    }
}

/// Contract tests for [`super::handle_line`], the sync prefix of the stdio
/// loop shared with the `mcp_jsonrpc` fuzz target.
///
/// These pin the wire frames from `tests/outer_fallback_contract.rs` at the
/// function level, so the extraction cannot change what the loop does and the
/// fuzz oracle has a deterministic premise to assert.
#[cfg(test)]
mod line_handler_tests {
    use super::{handle_line, LineOutcome, MAX_RESPONSE_OVERHEAD_BYTES};
    use serde_json::{json, Value};

    const MAX: usize = 1_000;

    fn assert_silent(line: &str) {
        match handle_line(line, MAX, "test") {
            LineOutcome::Silent => {}
            outcome => panic!("expected silence, got {outcome:?} for {line}"),
        }
    }

    fn respond(line: &str) -> Value {
        match handle_line(line, MAX, "test") {
            LineOutcome::Respond(text) => {
                serde_json::from_str(&text).expect("response line parses")
            }
            outcome => panic!("expected a response line, got {outcome:?} for {line}"),
        }
    }

    fn assert_outcome_eq(line: &str) {
        let first = handle_line(line, MAX, "test");
        let second = handle_line(line, MAX, "test");
        let key = |outcome: &LineOutcome| match outcome {
            LineOutcome::Silent => "silent".to_string(),
            LineOutcome::Respond(text) => format!("respond:{text}"),
            LineOutcome::ExecuteTool(plan) => format!(
                "execute:{}:{}:{}",
                serde_json::to_string(&plan.response_id).expect("id serializes"),
                plan.name,
                serde_json::to_string(&plan.arguments).expect("args serialize"),
            ),
        };
        assert_eq!(key(&first), key(&second), "not deterministic for {line}");
    }

    #[test]
    fn notifications_produce_no_output() {
        for line in [
            r#"{"jsonrpc":"2.0","method":"no/such/method"}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}"#,
            // A notification the version gate would have rejected stays silent too.
            r#"{"jsonrpc":"2.0","method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2099-01-01"}}}"#,
        ] {
            assert_silent(line);
            assert_outcome_eq(line);
        }
    }

    #[test]
    fn null_id_is_a_request_not_a_notification() {
        let response = respond(r#"{"jsonrpc":"2.0","method":"tools/list","params":{},"id":null}"#);
        assert_eq!(response.get("id"), Some(&Value::Null), "{response}");
        assert!(response.get("result").is_some(), "{response}");
        assert_outcome_eq(r#"{"jsonrpc":"2.0","method":"tools/list","params":{},"id":null}"#);
    }

    #[test]
    fn duplicate_top_level_members_produce_no_output() {
        for line in [
            // Duplicate method: last-wins would answer tools/list for id 3.
            r#"{"jsonrpc":"2.0","method":"no/such","method":"tools/list","params":{},"id":3}"#,
            // Duplicate params: last-wins would take the version-mismatched one.
            r#"{"jsonrpc":"2.0","method":"tools/list","params":{},"params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2099-01-01"}},"id":4}"#,
            // Duplicate id: last-wins would answer with id 62.
            r#"{"jsonrpc":"2.0","method":"tools/list","params":{},"id":61,"id":62}"#,
        ] {
            assert_silent(line);
            assert_outcome_eq(line);
        }
    }

    #[test]
    fn duplicate_unknown_top_level_member_echoes_the_request_id() {
        // Unknown members are ignored (no deny_unknown_fields), so a
        // duplicate of one nobody reads is not a last-wins ambiguity.
        // The mcp_jsonrpc oracle must treat this as respondable, matching
        // the handler. Seed `duplicate-unknown-member` is this line plus a
        // trailing newline.
        let line = r#"{"jsonrpc":"2.0","metNod":"no/such","methoonrpc":"2.0","metNod":"no/such","method":"tools/list","paramsd":"tools/list","params":{},"id":3}"#;
        let response = respond(line);
        assert_eq!(
            response.get("id"),
            Some(&json!(3)),
            "duplicate unknown member must still echo id 3: {response}"
        );
        assert!(
            response.get("result").is_some(),
            "tools/list with a duplicated unknown member is still answered: {response}"
        );
        assert_outcome_eq(line);
    }

    #[test]
    fn empty_and_unparsable_lines_are_silent() {
        for line in [
            "",
            "   ",
            "\n",
            "NOT_JSON",
            "42",
            "[1, 2]",
            r#""just a string""#,
            // Valid JSON but not a request: missing method.
            r#"{"jsonrpc":"2.0","id":1}"#,
        ] {
            assert_silent(line);
            assert_outcome_eq(line);
        }
    }

    #[test]
    fn oversize_line_is_refused_with_id_null() {
        let sentinel = "OVERSIZE_REFUSAL_SENTINEL";
        let line = format!(
            "{{\"jsonrpc\":\"2.0\",\"method\":\"tools/call\",\"params\":{{\"huge\":\"{sentinel}{}\"}},\"id\":1}}",
            "x".repeat(2_000)
        );
        assert!(line.len() > MAX, "fixture must exceed the limit");
        let response = respond(&line);
        assert_eq!(response.get("id"), Some(&Value::Null), "{response}");
        assert!(response.get("result").is_none(), "{response}");
        let error = response.get("error").expect("top-level error");
        assert_eq!(error.get("code"), Some(&json!(-32000)), "{response}");
        assert_eq!(
            error.get("message").and_then(Value::as_str),
            Some("Message too large"),
            "{response}"
        );
        assert_eq!(
            error.get("data"),
            Some(&json!({"kind": "transport_limit", "limit": MAX})),
            "{response}"
        );
        let wire = serde_json::to_string(&response).expect("response serializes");
        assert!(!wire.contains(sentinel), "refusal reflected input: {wire}");
        assert_outcome_eq(&line);
    }

    #[test]
    fn unknown_method_echoes_the_request_id() {
        let response = respond(r#"{"jsonrpc":"2.0","method":"no/such","id":3}"#);
        assert_eq!(response.get("id"), Some(&json!(3)), "{response}");
        assert_eq!(
            response.pointer("/error/code"),
            Some(&json!(-32601)),
            "{response}"
        );
    }

    #[test]
    fn version_refusal_echoes_the_request_id() {
        let response = respond(
            r#"{"jsonrpc":"2.0","method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2099-01-01"}},"id":7}"#,
        );
        assert_eq!(response.get("id"), Some(&json!(7)), "{response}");
        assert_eq!(
            response.pointer("/error/code"),
            Some(&json!(-32022)),
            "{response}"
        );
    }

    /// JSON-RPC 2.0 §4: `jsonrpc` MUST be exactly `"2.0"`. Checked once, after the notification
    /// skip, so a request is refused with its id echoed and a notification stays silent.
    #[test]
    fn wrong_jsonrpc_version_is_an_invalid_request() {
        for version in ["1.0", "2.1", "", "2.0 "] {
            let line = json!({"jsonrpc": version, "method": "tools/list", "params": {}, "id": 8})
                .to_string();
            assert_eq!(
                respond(&line),
                json!({"jsonrpc": "2.0", "error": {"code": -32600, "message": "Invalid Request"}, "id": 8}),
                "{line}"
            );
            assert_outcome_eq(&line);
            let notification =
                json!({"jsonrpc": version, "method": "tools/list", "params": {}}).to_string();
            assert_silent(&notification);
        }
    }

    /// A declared revision the reader cannot read is refused before dispatch: a `tools/call` for a
    /// known tool never becomes a plan, and an id-less line stays silent.
    #[test]
    fn unreadable_revision_is_refused_before_dispatch() {
        let refusal = |id: u64| {
            json!({
                "jsonrpc": "2.0",
                "error": {
                    "code": -32602,
                    "message": "Invalid params",
                    "data": {"kind": "malformed_request_metadata"}
                },
                "id": id
            })
        };
        for (id, params) in [
            (
                1,
                json!({"name": "assay_check_args", "arguments": {}, "_meta": {"io.modelcontextprotocol/protocolVersion": 20_251_125}}),
            ),
            (
                2,
                json!({"name": "assay_check_args", "arguments": {}, "_meta": 7}),
            ),
            (
                3,
                json!({"name": "assay_check_args", "arguments": {}, "_meta": {"io.modelcontextprotocol/protocolVersion": "latest"}}),
            ),
            (4, json!([])),
            (5, Value::Null),
        ] {
            let line =
                json!({"jsonrpc": "2.0", "method": "tools/call", "params": params, "id": id})
                    .to_string();
            assert_eq!(respond(&line), refusal(id), "{line}");
            assert_outcome_eq(&line);
            let notification =
                json!({"jsonrpc": "2.0", "method": "tools/call", "params": params}).to_string();
            assert_silent(&notification);
        }
    }

    #[test]
    fn tools_call_envelope_faults_echo_the_request_id() {
        let missing = respond(r#"{"jsonrpc":"2.0","method":"tools/call","id":10}"#);
        assert_eq!(missing.get("id"), Some(&json!(10)), "{missing}");
        assert_eq!(
            missing.get("error").and_then(|e| e.get("data")),
            Some(&json!({"kind": "malformed_call"})),
            "{missing}"
        );

        let unknown = respond(
            r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"not_a_real_tool","arguments":{}},"id":11}"#,
        );
        assert_eq!(unknown.get("id"), Some(&json!(11)), "{unknown}");
        assert_eq!(
            unknown.get("error").and_then(|e| e.get("data")),
            Some(&json!({"kind": "unknown_tool"})),
            "{unknown}"
        );
    }

    #[test]
    fn tools_call_for_a_known_tool_plans_execution() {
        let line = r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"assay_check_args","arguments":{}},"id":9}"#;
        match handle_line(line, MAX, "test") {
            LineOutcome::ExecuteTool(plan) => {
                assert_eq!(plan.response_id, Some(json!(9)));
                assert_eq!(plan.name, "assay_check_args");
                assert_eq!(plan.arguments, json!({}));
                assert!(plan.params.is_some(), "plan must carry params");
            }
            outcome => panic!("expected a planned tools/call, got {outcome:?}"),
        }
        assert_outcome_eq(line);
    }

    #[test]
    fn initialize_answers_with_the_negotiated_version() {
        let response = respond(
            r#"{"jsonrpc":"2.0","method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"t","version":"1"}},"id":1}"#,
        );
        assert_eq!(response.get("id"), Some(&json!(1)), "{response}");
        assert_eq!(
            response.pointer("/result/protocolVersion"),
            Some(&json!("2025-11-25")),
            "{response}"
        );
    }

    #[test]
    fn initialized_with_an_id_stays_silent() {
        assert_silent(
            r#"{"jsonrpc":"2.0","method":"notifications/initialized","params":{},"id":5}"#,
        );
    }

    #[test]
    fn tools_list_response_fits_the_fuzz_overhead() {
        // The legacy list, and the 2026-07-28 list, which adds the cache members and the server
        // identity under `_meta` to the same tools.
        for line in [
            r#"{"jsonrpc":"2.0","method":"tools/list","params":{},"id":1}"#,
            r#"{"jsonrpc":"2.0","method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}},"id":1}"#,
        ] {
            match handle_line(line, MAX, "test") {
                LineOutcome::Respond(text) => {
                    assert!(text.contains("\"tools\":["), "not a tool list: {text}");
                    assert!(
                        text.len() <= MAX_RESPONSE_OVERHEAD_BYTES,
                        "tools/list response ({} bytes) outgrew the fuzz ceiling ({MAX_RESPONSE_OVERHEAD_BYTES})",
                        text.len()
                    );
                }
                outcome => panic!("expected tools/list response, got {outcome:?}"),
            }
            assert_outcome_eq(line);
        }
    }
}
