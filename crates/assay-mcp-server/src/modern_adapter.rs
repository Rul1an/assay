//! The MCP 2026-07-28 stateless server arm.
//!
//! [`crate::server::handle_line`] routes every request that declares `2026-07-28` in
//! `_meta["io.modelcontextprotocol/protocolVersion"]` here, through [`plan`]. Every other request
//! keeps the legacy dispatch. There is no session, no `initialize` and no `Mcp-Session-Id`: each
//! request carries its own metadata, so any instance can serve any request.

use crate::server::{
    execute_tool_call, next_rid, ToolCallPlan, ERROR_METHOD_NOT_FOUND,
    ERROR_UNSUPPORTED_PROTOCOL_VERSION, MODERN_PROTOCOL_VERSION,
};
use crate::tools::{self, CallToolDispatch, ToolContext};
use assay_core::mcp::{observe_request_params, RequestMetadata};
use serde_json::{json, Value};

const CLIENT_CAPABILITIES_META_KEY: &str = "io.modelcontextprotocol/clientCapabilities";

/// Where a 2026-07-28 result names the server that produced it (spec PR #3002: servers SHOULD
/// include it on every result).
const SERVER_INFO_META_KEY: &str = "io.modelcontextprotocol/serverInfo";

/// JSON-RPC invalid params. Used when required per-request metadata is absent.
pub const ERROR_INVALID_PARAMS: i32 = -32602;

/// JSON-RPC internal error.
const ERROR_INTERNAL: i32 = -32603;

/// Conservative initial cache policy. Change only with explicit evidence.
pub struct CachePolicy {
    pub ttl_ms: u64,
    pub scope: &'static str,
}

impl CachePolicy {
    pub const INITIAL: Self = Self {
        ttl_ms: 0,
        scope: "private",
    };
}

pub const CACHE_TTL_MS: u64 = CachePolicy::INITIAL.ttl_ms;
pub const CACHE_SCOPE: &str = CachePolicy::INITIAL.scope;

/// Zero-sized adapter: no session, no initialize, no `Mcp-Session-Id`.
#[derive(Clone, Copy, Default)]
pub struct StatelessAdapter;

impl StatelessAdapter {
    pub fn new() -> Self {
        Self
    }

    pub async fn serve(&self, request: &Value, ctx: Option<&ToolContext>) -> Value {
        serve(request, ctx).await
    }
}

/// What one 2026-07-28 request turns into before any tool runs.
///
/// The sync half shared by the stdio loop (through [`crate::server::handle_line`]) and by
/// [`serve`], so the two cannot answer the same request two ways.
pub(crate) enum ModernPlan {
    /// A complete result for `server/discover` or `tools/list`.
    Result(Value),
    /// A refusal before any method ran.
    Error {
        code: i32,
        message: &'static str,
        data: Option<Value>,
    },
    /// A classified `tools/call`: run it through the one executor, then [`complete_call`].
    Call(CallToolDispatch),
}

/// Plan one 2026-07-28 request from its method and its `params` exactly as they arrived.
///
/// The metadata is read first, so a request that cannot be served in this revision is refused
/// whatever its method. `ping` and `initialize` are not methods of this revision and answer
/// `-32601` like any other unknown method.
pub(crate) fn plan(method: &str, params: Option<&Value>) -> ModernPlan {
    match validate_request_metadata(params) {
        Ok(()) => {}
        Err(AdapterFault::InvalidParams) => {
            return ModernPlan::Error {
                code: ERROR_INVALID_PARAMS,
                message: "Invalid params",
                data: None,
            };
        }
        Err(AdapterFault::UnsupportedVersion(requested)) => {
            return ModernPlan::Error {
                code: ERROR_UNSUPPORTED_PROTOCOL_VERSION,
                message: "unsupported protocol version",
                data: Some(json!({
                    "requested": requested,
                    "supported": [MODERN_PROTOCOL_VERSION],
                })),
            };
        }
    }

    match method {
        "server/discover" => ModernPlan::Result(discover_result()),
        "tools/list" => ModernPlan::Result(list_tools_result()),
        "tools/call" => match tools::classify_call_tool_params(params) {
            Ok(dispatch) => ModernPlan::Call(dispatch),
            Err(fault) => ModernPlan::Error {
                code: fault.code(),
                message: fault.message(),
                data: Some(fault.data()),
            },
        },
        _ => ModernPlan::Error {
            code: ERROR_METHOD_NOT_FOUND,
            message: "Method not found",
            data: None,
        },
    }
}

/// Serve one modern request in process. Any instance can serve any request.
pub async fn serve(request: &Value, ctx: Option<&ToolContext>) -> Value {
    let id = request.get("id").cloned();
    let method = request.get("method").and_then(Value::as_str).unwrap_or("");
    match plan(method, request.get("params")) {
        ModernPlan::Result(result) => ok_response(id, result),
        ModernPlan::Error {
            code,
            message,
            data,
        } => error_response(id, code, message, data),
        ModernPlan::Call(dispatch) => match ctx {
            Some(ctx) => call_tool(ctx, request, id, dispatch).await,
            None => error_response(id, ERROR_INVALID_PARAMS, "Invalid params", None),
        },
    }
}

enum AdapterFault {
    InvalidParams,
    UnsupportedVersion(String),
}

/// The declared revision is read with assay-core's reader, the one the legacy gate uses, so the
/// two arms cannot read the same request two ways.
fn validate_request_metadata(params: Option<&Value>) -> Result<(), AdapterFault> {
    match observe_request_params(params) {
        RequestMetadata::Present(version) if version == MODERN_PROTOCOL_VERSION => {}
        RequestMetadata::Present(version) => {
            return Err(AdapterFault::UnsupportedVersion(version));
        }
        // Absent (this revision requires the metadata), Malformed, and any reading a later
        // assay-core adds.
        _ => return Err(AdapterFault::InvalidParams),
    }

    // `Present` already established that `params` and `params._meta` are objects.
    match params
        .and_then(|params| params.get("_meta"))
        .and_then(|meta| meta.get(CLIENT_CAPABILITIES_META_KEY))
    {
        Some(Value::Object(_)) => Ok(()),
        _ => Err(AdapterFault::InvalidParams),
    }
}

/// Every 2026-07-28 result names this server under `_meta`, from the one function the legacy
/// handshake and `assay_server_identity` use, so no surface can report a different identity.
fn stamp_server_info(result: &mut Value) {
    result["_meta"] = json!({ SERVER_INFO_META_KEY: tools::server_identity::server_info() });
}

fn cacheable_members() -> Value {
    json!({
        "resultType": "complete",
        "ttlMs": CACHE_TTL_MS,
        "cacheScope": CACHE_SCOPE,
    })
}

fn discover_result() -> Value {
    let mut result = cacheable_members();
    result["capabilities"] = json!({ "tools": {} });
    result["supportedVersions"] = json!([MODERN_PROTOCOL_VERSION]);
    stamp_server_info(&mut result);
    result
}

fn list_tools_result() -> Value {
    let mut result = cacheable_members();
    result["tools"] = Value::Array(tools::list_tools());
    stamp_server_info(&mut result);
    result
}

/// Turn the executor's `CallToolResult` into a 2026-07-28 result. The stdio loop calls this for
/// every plan whose request declared 2026-07-28, and so does [`serve`].
pub(crate) fn complete_call(mut result: Value) -> Value {
    result["resultType"] = json!("complete");
    stamp_server_info(&mut result);
    result
}

/// Run a classified `tools/call` through the server's one executor, the one the stdio loop uses,
/// so this arm gets the timeout, the `tool_decision` event with its traceparent, and the
/// `structuredContent` mirror by construction rather than by copying them.
async fn call_tool(
    ctx: &ToolContext,
    request: &Value,
    id: Option<Value>,
    dispatch: CallToolDispatch,
) -> Value {
    let plan = ToolCallPlan {
        response_id: id.clone(),
        name: dispatch.name,
        arguments: dispatch.arguments,
        params: request.get("params").cloned(),
    };
    let bytes_in = serde_json::to_vec(request).map_or(0, |bytes| bytes.len());
    match execute_tool_call(ctx, &plan, &next_rid(), bytes_in).await {
        Ok(result) => ok_response(id, complete_call(result)),
        // Only a fixed fail-closed payload that cannot be built reaches here.
        Err(_) => error_response(id, ERROR_INTERNAL, "Internal error", None),
    }
}

fn ok_response(id: Option<Value>, result: Value) -> Value {
    let mut response = json!({
        "jsonrpc": "2.0",
        "result": result
    });
    if let Some(id) = id {
        response["id"] = id;
    }
    response
}

fn error_response(id: Option<Value>, code: i32, message: &str, data: Option<Value>) -> Value {
    let mut error = json!({
        "code": code,
        "message": message
    });
    if let Some(data) = data {
        error["data"] = data;
    }
    let mut response = json!({
        "jsonrpc": "2.0",
        "error": error
    });
    if let Some(id) = id {
        response["id"] = id;
    }
    response
}

#[cfg(test)]
mod claims_boundary_tests {
    use super::{complete_call, discover_result, list_tools_result, SERVER_INFO_META_KEY};
    use crate::claims_backstop::assert_no_unearned_status;
    use serde_json::json;

    /// ADR-042 stop list, ADR-043 §2: the modern results put Assay's own words on the wire, so
    /// they meet the same claims boundary as the legacy handshake.
    ///
    /// What this arm adds is the envelope: `resultType`, the cache members and the server
    /// identity under `_meta`. The tool entries inside `tools/list` are the legacy list's own
    /// (`modern_stdio_wire` pins them equal), and one of them carries a non-claim the denylist
    /// cannot tell from a claim ("not ... compliance"), so the list is checked without them.
    #[test]
    fn modern_results_assert_no_unearned_status() {
        assert_no_unearned_status("server/discover result", &discover_result());
        let mut listed = list_tools_result();
        listed["tools"] = json!([]);
        assert_no_unearned_status("tools/list envelope", &listed);
        let call = complete_call(json!({"content": [], "isError": false}));
        assert_no_unearned_status("tools/call result", &call);
    }

    /// The server identity under `_meta` is the one the handshake reports, and nothing else.
    #[test]
    fn modern_results_name_the_server_and_nothing_more() {
        for result in [
            discover_result(),
            list_tools_result(),
            complete_call(json!({})),
        ] {
            assert_eq!(
                result["_meta"],
                json!({ SERVER_INFO_META_KEY: crate::tools::server_identity::server_info() }),
                "{result}"
            );
        }
    }
}
