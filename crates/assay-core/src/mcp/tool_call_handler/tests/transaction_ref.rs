use super::super::{HandleResult, ToolCallHandler, ToolCallHandlerConfig};
use super::fixtures::{make_tool_call_request, CapturingEmitter};
use crate::mcp::decision::reason_codes;
use crate::mcp::policy::{McpPolicy, PolicyState};
use crate::runtime::{
    Authorizer, AuthzConfig, MandateData, MandateKind, MandateStore, OperationClass,
};
use chrono::{TimeZone, Utc};
use serde_json::{json, Value};
use std::sync::Arc;

// Independently computed SHA-256 of the literal ASCII bytes {"amount":4000}.
const ORDER_REF: &str = "sha256:b4cc37823b92752d281e1be62bd10a6bf265cb72ee2de66b11d3df7f9b26d9d0";

fn check_decision(
    class: OperationClass,
    reference: Option<&str>,
    object: Option<Value>,
    expected_reason: &str,
    expected_match: Option<bool>,
) {
    let emitter = Arc::new(CapturingEmitter::new());
    let handler = ToolCallHandler::new(
        McpPolicy::default(),
        Some(Authorizer::new(
            MandateStore::memory().unwrap(),
            AuthzConfig::default(),
        )),
        emitter.clone(),
        ToolCallHandlerConfig {
            commit_tools: vec!["purchase_item".into()],
            write_tools: vec!["update_cart".into()],
            ..Default::default()
        },
    );
    let tool = match class {
        OperationClass::Read => "search_products",
        OperationClass::Write => "update_cart",
        OperationClass::Commit => "purchase_item",
    };
    let mandate = MandateData {
        mandate_id: "sha256:test".into(),
        mandate_kind: MandateKind::Transaction,
        audience: "org/app".into(),
        issuer: "auth.example".into(),
        tool_patterns: vec![tool.into()],
        operation_class: Some(class),
        transaction_ref: reference.map(str::to_owned),
        not_before: None,
        expires_at: None,
        single_use: false,
        max_uses: None,
        nonce: None,
        canonical_digest: "sha256:test".into(),
        key_id: "sha256:key".into(),
    };
    let result = handler.handle_tool_call_at(
        Utc.with_ymd_and_hms(2030, 1, 1, 12, 0, 0).unwrap(),
        &make_tool_call_request(tool, json!({})),
        &mut PolicyState::default(),
        None,
        None,
        Some(&mandate),
        object.as_ref(),
    );
    let returned = match &result {
        HandleResult::Allow {
            receipt: Some(_),
            decision_event,
            ..
        } if expected_reason == reason_codes::P_MANDATE_VALID => decision_event,
        HandleResult::Deny { decision_event, .. }
            if expected_reason == reason_codes::M_TRANSACTION_REF_MISMATCH =>
        {
            decision_event
        }
        _ => panic!("unexpected outcome: {result:?}"),
    };
    let events = emitter.0.lock().unwrap();
    assert_eq!(events.len(), 1);
    for (view, event) in [("emitted", &events[0]), ("returned", returned)] {
        assert_eq!(event.data.reason_code, expected_reason);
        let wire = serde_json::to_value(event).unwrap();
        let data = wire["data"].as_object().unwrap();
        assert_eq!(
            data.get("transaction_ref_match"),
            expected_match.map(Value::Bool).as_ref(),
            "{tool}: {view}"
        );
    }
}

#[test]
fn read_without_reference() {
    check_decision(
        OperationClass::Read,
        None,
        None,
        reason_codes::P_MANDATE_VALID,
        None,
    );
}

#[test]
fn write_with_reference_but_no_comparison() {
    check_decision(
        OperationClass::Write,
        Some(ORDER_REF),
        Some(json!({"amount":4000})),
        reason_codes::P_MANDATE_VALID,
        None,
    );
}

#[test]
fn read_with_different_object() {
    check_decision(
        OperationClass::Read,
        Some(ORDER_REF),
        Some(json!({"amount":4001})),
        reason_codes::P_MANDATE_VALID,
        None,
    );
}

#[test]
fn commit_without_reference() {
    check_decision(
        OperationClass::Commit,
        None,
        Some(json!({"amount":4000})),
        reason_codes::P_MANDATE_VALID,
        None,
    );
}

#[test]
fn commit_with_matching_object() {
    check_decision(
        OperationClass::Commit,
        Some(ORDER_REF),
        Some(json!({"amount":4000})),
        reason_codes::P_MANDATE_VALID,
        Some(true),
    );
}

#[test]
fn commit_with_changed_amount() {
    check_decision(
        OperationClass::Commit,
        Some(ORDER_REF),
        Some(json!({"amount":4001})),
        reason_codes::M_TRANSACTION_REF_MISMATCH,
        None,
    );
}

#[test]
fn commit_with_missing_object() {
    check_decision(
        OperationClass::Commit,
        Some(ORDER_REF),
        None,
        reason_codes::M_TRANSACTION_REF_MISMATCH,
        None,
    );
}
