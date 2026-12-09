use super::identity::{select_relayed_tool_identity, ToolIdentity};
use assay_common::unique_value::UniqueValue;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpInputFormat {
    Inspector,
    JsonRpc,
    StreamableHttp,
    HttpSse,
}

impl McpInputFormat {
    pub fn from_cli_label(label: &str) -> Option<Self> {
        match label {
            "inspector" | "mcp-inspector" | "mcp-inspector@v1" => Some(Self::Inspector),
            "jsonrpc" => Some(Self::JsonRpc),
            "streamable-http" => Some(Self::StreamableHttp),
            "http-sse" | "sse-legacy" => Some(Self::HttpSse),
            _ => None,
        }
    }
}

/// Minimal MCP tool definition (enough for tools/list).
#[derive(Debug, Clone, Serialize)]
pub struct McpToolDef {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// MCP often uses JSON Schema-like shapes; keep as Value.
    #[serde(default)]
    pub input_schema: Option<serde_json::Value>,
    /// Cryptographic identity (computed at runtime or pinned in policy)
    #[serde(default)]
    pub tool_identity: Option<ToolIdentity>,
}

impl<'de> Deserialize<'de> for McpToolDef {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            name: String,
            description: Option<String>,
            input_schema: Option<serde_json::Value>,
            #[serde(rename = "_meta")]
            meta: Option<UniqueValue>,
            tool_identity: Option<UniqueValue>,
        }

        let wire = Wire::deserialize(deserializer)?;
        // The wire buffers reject repeated members before either location is selected.
        let meta = wire
            .meta
            .map(UniqueValue::into_native_value)
            .transpose()
            .map_err(serde::de::Error::custom)?;
        let legacy = wire
            .tool_identity
            .map(UniqueValue::into_native_value)
            .transpose()
            .map_err(serde::de::Error::custom)?;
        let tool_identity = select_relayed_tool_identity(meta.as_ref(), legacy.as_ref())
            .map(ToolIdentity::deserialize)
            .transpose()
            .map_err(serde::de::Error::custom)?;
        Ok(Self {
            name: wire.name,
            description: wire.description,
            input_schema: wire.input_schema,
            tool_identity,
        })
    }
}

/// Wrapper for MCP events with metadata needed for deterministic sorting (P0.3).
#[derive(Debug, Clone)]
pub struct McpEvent {
    /// Line number in original file (JSON-RPC) or array index (Inspector).
    /// Used as stable sort fallback.
    pub source_line: u64,

    /// Best-effort timestamp in milliseconds.
    pub timestamp_ms: Option<u64>,

    /// JSON-RPC ID (stringified) for request/response correlation (P0.2).
    pub jsonrpc_id: Option<String>,

    /// Bounded MCP authorization-discovery summary observed on this event path.
    pub auth_discovery: McpAuthorizationDiscovery,

    pub payload: McpPayload,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct McpAuthorizationDiscovery {
    pub visible: bool,
    pub source_kind: McpAuthorizationDiscoverySourceKind,
    pub resource_metadata_visible: bool,
    pub authorization_servers_visible: bool,
    pub scope_challenge_visible: bool,
}

impl McpAuthorizationDiscovery {
    pub fn merge_from(&mut self, other: &Self) {
        self.visible |= other.visible;
        self.resource_metadata_visible |= other.resource_metadata_visible;
        self.authorization_servers_visible |= other.authorization_servers_visible;
        self.scope_challenge_visible |= other.scope_challenge_visible;

        if self.source_kind == McpAuthorizationDiscoverySourceKind::Unknown
            && other.source_kind != McpAuthorizationDiscoverySourceKind::Unknown
        {
            self.source_kind = other.source_kind;
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum McpAuthorizationDiscoverySourceKind {
    #[default]
    Unknown,
    WwwAuthenticate,
}

#[derive(Debug, Clone)]
pub enum McpPayload {
    SessionStart {
        raw: serde_json::Value,
    },

    ToolsListRequest {
        raw: serde_json::Value,
    },
    ToolsListResponse {
        tools: Vec<McpToolDef>,
        raw: serde_json::Value,
    },

    ToolCallRequest {
        name: String,
        arguments: serde_json::Value,
        raw: serde_json::Value,
    },
    ToolCallResponse {
        result: serde_json::Value,
        is_error: bool,
        raw: serde_json::Value,
    },

    SessionEnd {
        raw: serde_json::Value,
    },

    /// Anything else for forward-compat.
    Other {
        raw: serde_json::Value,
    },
}

#[cfg(test)]
mod tool_definition_tests {
    use super::*;
    use crate::mcp::identity::TOOL_IDENTITY_META_KEY;
    use serde_json::json;

    #[test]
    fn relayed_identity_rejects_duplicate_members_before_selection() {
        let identity =
            serde_json::to_string(&ToolIdentity::new("server", "example", &None, &None)).unwrap();
        let dup = format!(
            r#"{{"server_id":"server",{}}}"#,
            identity.strip_prefix('{').unwrap()
        );
        let cases = [
            format!(r#"{{"name":"example","tool_identity":{dup}}}"#),
            format!(r#"{{"name":"example","_meta":{{"dev.assay/tool_identity":{dup}}}}}"#),
            format!(
                r#"{{"name":"example","_meta":{{"dev.assay/tool_identity":{identity},"dev.assay/tool_identity":{identity}}}}}"#
            ),
        ];
        for json in cases {
            assert!(serde_json::from_str::<McpToolDef>(&json).is_err());
        }
    }

    #[test]
    fn relayed_identity_prefers_meta_and_accepts_legacy_when_absent() {
        let legacy = ToolIdentity::new("legacy", "example", &None, &None);
        let preferred = ToolIdentity::new("preferred", "example", &None, &None);
        let old = json!({"name": "example", "tool_identity": legacy});
        let mut new = old.clone();
        new["_meta"] = json!({ (TOOL_IDENTITY_META_KEY): preferred });

        let decode = |tool| serde_json::from_value::<McpToolDef>(tool).map(|d| d.tool_identity);
        assert_eq!(decode(old).unwrap(), Some(legacy));
        assert_eq!(decode(new.clone()).unwrap(), Some(preferred.clone()));
        new.as_object_mut().unwrap().remove("tool_identity");
        assert_eq!(decode(new.clone()).unwrap(), Some(preferred));
        new["_meta"][TOOL_IDENTITY_META_KEY] = serde_json::Value::Null;
        new["tool_identity"] =
            serde_json::to_value(ToolIdentity::new("legacy", "example", &None, &None)).unwrap();
        assert!(decode(new).is_err());
    }
}
