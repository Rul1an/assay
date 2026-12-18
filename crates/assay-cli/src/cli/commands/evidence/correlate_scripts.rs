//! Read-only projection. Script membership is supplied by the operator.
use assay_core::mcp::observe_request_params;
use assay_evidence::{
    incident_package::verify::request_pairs::{paired_requests, DECISION_BYTES, RECEIPT_BYTES},
    json_strict::validate_json_strict,
    IncidentReason::{self, InputShape, ResourceSelected},
};
use serde::Deserialize;
use serde_json::{json, value::RawValue, Value};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Debug, Clone, clap::Args)]
pub struct Args {
    /// Original --request-receipts-out sidecar
    #[arg(long)]
    receipts: PathBuf,
    /// Original --decision-log for the same capture
    #[arg(long)]
    decisions: PathBuf,
    /// JSON with expected scope, optional session and script_ids from one turn
    #[arg(long)]
    turn: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Turn {
    scope: String,
    session: Option<String>,
    script_ids: Vec<Value>,
}

impl Turn {
    fn classify<'a>(&self, scope: &Value, meta: &'a Value) -> (&'static str, Option<&'a str>) {
        let unknown = ("unlinked", None);
        if scope != &self.scope {
            return unknown;
        }
        let session = self.session.as_deref();
        let observed = meta.get("agent-session-id");
        if session
            .zip(observed)
            .is_some_and(|(expected, actual)| actual != expected)
        {
            return unknown;
        }
        let Some(reference) = meta.get("agent-tool-call-request-id") else {
            return if self.script_ids.len() > 1 {
                ("ambiguous", None)
            } else {
                unknown
            };
        };
        if session.is_none_or(str::is_empty) || observed.is_none() || !reference.is_string() {
            return unknown;
        }
        match self.script_ids.iter().filter(|id| *id == reference).count() {
            0 => unknown,
            1 => ("caller_asserted", reference.as_str()),
            _ => ("ambiguous", None),
        }
    }
}

/// JSON for comparing two requests. A number keeps its text: `Value` rounds an integer past `u64`
/// or a long decimal to an `f64`, and two different calls would then compare equal.
#[derive(PartialEq)]
enum Exact<'a> {
    Object(BTreeMap<String, Exact<'a>>),
    Array(Vec<Exact<'a>>),
    Number(&'a str),
    Scalar(Value),
}

impl<'a> Exact<'a> {
    fn read(raw: &'a RawValue) -> serde_json::Result<Self> {
        let text = raw.get();
        Ok(match text.as_bytes().first() {
            Some(b'{') => Self::Object(
                serde_json::from_str::<BTreeMap<String, &RawValue>>(text)?
                    .into_iter()
                    .map(|(name, member)| Ok((name, Self::read(member)?)))
                    .collect::<serde_json::Result<_>>()?,
            ),
            Some(b'[') => Self::Array(
                serde_json::from_str::<Vec<&RawValue>>(text)?
                    .into_iter()
                    .map(Self::read)
                    .collect::<serde_json::Result<_>>()?,
            ),
            Some(b'-' | b'0'..=b'9') => Self::Number(text),
            _ => Self::Scalar(serde_json::from_str(text)?),
        })
    }

    /// What one `tools/call` line asks for: its `params` without the caller's `_meta`.
    fn call(line: &'a str) -> serde_json::Result<Self> {
        #[derive(Deserialize)]
        struct Request<'a> {
            #[serde(borrow)]
            params: &'a RawValue,
        }
        let mut params = Self::read(serde_json::from_str::<Request<'_>>(line)?.params)?;
        if let Self::Object(members) = &mut params {
            members.remove("_meta");
        }
        Ok(params)
    }
}

fn project(args: Args) -> Result<Vec<Value>, IncidentReason> {
    let read = |path: &PathBuf, limit: usize| {
        super::incident_input::read_file(path, limit as u64, ResourceSelected, true).map(|p| p.0)
    };
    let bytes = read(&args.turn, 65536)?;
    let text = std::str::from_utf8(&bytes).map_err(|_| InputShape)?;
    validate_json_strict(text).map_err(|_| InputShape)?;
    let turn: Turn = serde_json::from_str(text).map_err(|_| InputShape)?;
    if turn.scope.is_empty()
        || !turn
            .script_ids
            .iter()
            .all(|id| id.as_str().is_some_and(|s| !s.is_empty()) || id.is_i64() || id.is_u64())
    {
        return Err(InputShape);
    }
    let pairs = paired_requests(
        &read(&args.receipts, RECEIPT_BYTES)?,
        &read(&args.decisions, DECISION_BYTES)?,
    )?;
    let mut rows = Vec::new();
    let mut calls: Vec<(&Value, Exact<'_>)> = Vec::new();
    for (receipt, request) in &pairs {
        let metadata = observe_request_params(request.get("params"));
        let (state, version) = metadata.receipt_fields();
        if receipt["declared_protocol_version_state"] != state
            || receipt["declared_protocol_version"] != json!(version)
        {
            return Err(InputShape);
        }
        let line = receipt["request_line"].as_str().ok_or(InputShape)?;
        let call = Exact::call(line).map_err(|_| InputShape)?;
        let earlier = calls.iter().find(|(_, seen)| *seen == call).map(|c| c.0);
        let (status, reference) = turn.classify(&receipt["scope"], &request["params"]["_meta"]);
        let mut row = json!({
            "scope": receipt["scope"], "sequence": receipt["sequence"],
            "decision_event_id": receipt["decision_event_id"], "script_correlation": status,
            "earlier_equal_sequence": earlier,
        });
        if let Some(id) = reference {
            row["agent-tool-call-request-id"] = json!(id);
        }
        if earlier.is_none() {
            calls.push((&receipt["sequence"], call));
        }
        rows.push(row);
    }
    Ok(rows)
}

pub(super) fn run(args: Args) -> anyhow::Result<i32> {
    match project(args) {
        Ok(rows) => Ok(crate::output_write::write_stdout_json(
            &serde_json::to_string(&rows)?,
        )),
        Err(reason) => {
            eprintln!("script correlation refused ({reason:?})");
            Ok(2)
        }
    }
}
