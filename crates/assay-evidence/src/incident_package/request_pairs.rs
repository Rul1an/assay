//! Exact byte pairing for offline inspection. This does not admit a package join.
use super::{parse_decision, parse_strict_json, request_sidecar, IncidentReason};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const MAX_LINE: usize = 1024 * 1024;
const MAX_RECORDS: usize = 48;
/// Sidecar capture ceiling, including observations.
pub const RECEIPT_BYTES: usize = 4 * MAX_LINE;
/// One emitted decision per receipt at most.
pub const DECISION_BYTES: usize = MAX_RECORDS * MAX_LINE;

/// Return (receipt, original request) pairs in sidecar order only after resolving
/// every decision exactly once. The caller must bound both reads before allocation.
pub fn paired_requests(
    receipts: &[u8],
    decisions: &[u8],
) -> Result<Vec<(Value, Value)>, IncidentReason> {
    use IncidentReason::{InputShape, ResourceSelected};
    if receipts.len() > RECEIPT_BYTES || decisions.len() > DECISION_BYTES {
        return Err(ResourceSelected);
    }
    let mut pending = BTreeMap::new();
    for line in decisions.split_inclusive(|b| *b == b'\n') {
        if line.len() > MAX_LINE || pending.len() >= MAX_RECORDS {
            return Err(ResourceSelected);
        }
        let hash = hex::encode(Sha256::digest(line));
        if !line.ends_with(b"\n") || pending.insert(hash, line).is_some() {
            return Err(InputShape);
        }
    }

    let mut state = request_sidecar::State::default();
    let mut seen = BTreeSet::new();
    let mut pairs = Vec::new();
    for (index, line) in receipts.split_inclusive(|b| *b == b'\n').enumerate() {
        if index >= MAX_RECORDS {
            return Err(ResourceSelected);
        }
        if !line.ends_with(b"\n") {
            return Err(InputShape);
        }
        let mut receipt = parse_strict_json(line).map_err(|_| InputShape)?;
        // Live wrap omits a non-unique call_id. Only adapt the in-memory
        // observation for validation. Package v1 still requires explicit null.
        let observation = receipt["schema"] == "assay.request_observation.v0";
        if observation && receipt.get("call_id").is_none() {
            receipt["call_id"] = Value::Null;
        }
        state.validate(&receipt).map_err(|_| InputShape)?;
        let raw = receipt["request_line"].as_str().ok_or(InputShape)?;
        if raw.len() > MAX_LINE {
            return Err(ResourceSelected);
        }
        if observation {
            continue;
        }
        let request = parse_strict_json(raw.as_bytes()).map_err(|_| InputShape)?;
        let digest = receipt["decision_sha256"].as_str().ok_or(InputShape)?;
        let event = parse_decision(pending.remove(digest).ok_or(IncidentReason::Digest)?)
            .map_err(|_| InputShape)?;
        if !raw.ends_with('\n')
            || raw.lines().count() != 1
            || request["jsonrpc"] != "2.0"
            || request["method"] != "tools/call"
            || request.get("result").is_some()
            || request.get("error").is_some()
            || request["params"]["name"] != event["data"]["tool"]
            || receipt["rpc_id_present"] != request.get("id").is_some()
            || request["id"] != receipt["rpc_id"]
            || request["id"] != event["data"]["request_id"]
            || event["id"] != receipt["decision_event_id"]
            || !seen.insert(event["id"].as_str().ok_or(InputShape)?.to_owned())
        {
            return Err(InputShape);
        }
        pairs.push((receipt, request));
    }
    if pairs.is_empty() || !pending.is_empty() {
        return Err(InputShape);
    }
    Ok(pairs)
}
