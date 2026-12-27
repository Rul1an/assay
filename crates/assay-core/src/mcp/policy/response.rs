use super::super::jsonrpc::{ContentItem, JsonRpcResponse, ToolResultBody};
use serde::Serialize;
use serde_json::Value;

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
