use super::super::jsonrpc::{ContentItem, JsonRpcResponse, ToolResultBody};
use serde::Serialize;
use serde_json::Value;

pub(super) const PIN_LABEL_MISMATCH: &str =
    "Server identity differs from the pin. Check --label against server_id before changing the pin";
pub(super) const PIN_DEFINITION_MISMATCH: &str =
    "Tool metadata or schema has changed without policy update";

/// Some clients forward only text. Never interpolate diagnostics, paths or values:
/// even schema errors can quote input. Redacted drift has no reason to distinguish.
pub(crate) fn wrap_denial_text(code: &str, contract: &Value) -> String {
    use crate::mcp::decision::reason_codes;
    const PREFIX: &str = "Content blocked by policy";
    let hint = match code {
        "E_TOOL_DENIED" => "Tool is explicitly denied.",
        "E_TOOL_NOT_ALLOWED" => "Tool is not in the allowlist.",
        "E_TOOL_DRIFT" => match contract.get("reason").and_then(Value::as_str) {
            Some(PIN_LABEL_MISMATCH) => {
                "Server identity differs from the pin. Check --label against server_id."
            }
            Some(PIN_DEFINITION_MISMATCH) => "Tool metadata or schema differs from the pin.",
            _ => "Tool identity differs from the pin.",
        },
        "E_TOOL_UNOBSERVED" => "No unambiguous current definition. List tools in this session.",
        "E_ARG_SCHEMA" => "Arguments do not match the policy schema.",
        "E_SCHEMA_COMPILE" => "The policy schema could not be compiled.",
        "E_TOOL_UNCONSTRAINED" => "Policy requires an argument schema for this tool.",
        "E_RATE_LIMIT" => "A request or tool call limit was reached.",
        reason_codes::P_APPROVAL_REQUIRED => "A valid approval is required.",
        reason_codes::P_RESTRICT_SCOPE => "The call does not meet the scope restriction.",
        reason_codes::P_REDACT_ARGS => "Required redaction could not be applied.",
        _ => return PREFIX.to_owned(),
    };
    format!("{PREFIX}: {code}. {hint}")
}

pub fn make_deny_response(id: Value, msg: &str, contract: Value) -> String {
    make_wrap_deny_response(id, msg, contract, false, false)
}

pub(crate) fn make_wrap_deny_response(
    id: Value,
    msg: &str,
    contract: Value,
    typed: bool,
    has_output_schema: bool,
) -> String {
    #[derive(Serialize)]
    struct Denial {
        #[serde(rename = "resultType", skip_serializing_if = "Option::is_none")]
        result_type: Option<&'static str>,
        #[serde(flatten)]
        body: ToolResultBody,
        #[serde(rename = "_meta", skip_serializing_if = "Option::is_none")]
        meta: Option<Value>,
    }
    #[derive(Serialize)]
    struct Payload {
        result: Denial,
    }
    // Clients may validate structuredContent against the tool's outputSchema
    // even on errors. A policy denial is not output from the tool.
    let mut body = deny_body(msg, contract);
    let meta = if has_output_schema {
        Some(serde_json::json!({"dev.assay/denial": body.structured_content.take()}))
    } else {
        None
    };
    let resp = JsonRpcResponse {
        jsonrpc: "2.0",
        id,
        payload: Payload {
            result: Denial {
                result_type: typed.then_some("complete"),
                body,
                meta,
            },
        },
    };
    serde_json::to_string(&resp).unwrap_or_default() + "\n"
}

fn deny_body(msg: &str, contract: Value) -> ToolResultBody {
    ToolResultBody {
        content: vec![ContentItem::Text {
            text: msg.to_string(),
        }],
        is_error: true,
        structured_content: Some(contract),
    }
}
