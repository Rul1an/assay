use assay_core::mcp::RequestMetadata;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

use super::{establish, io::forward_line, observer::Observer, relay_routing};

/// The detailed result of a proxy-originated establish run. The carrier (`assay.manifest_establish.v0`)
/// collapses every non-complete variant to `EstablishFailed` per #1659; the runner returns the specific
/// reason so the wiring can log/diagnose timeout vs partial vs transport vs upstream error without
/// expanding the coarse carrier contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EstablishRunOutcome {
    /// A terminal (no-`nextCursor`) page completed the chain.
    Complete,
    /// The total deadline elapsed before any page was received.
    TimedOut,
    /// At least one page arrived but the chain did not reach a terminal page within the deadline.
    Partial,
    /// Failed to write the synthetic request, or the response channel dropped.
    TransportError,
    /// The upstream answered a synthetic request with a JSON-RPC error.
    ErrorResponse,
    /// A reserved id was already pending (unreachable with the monotonic counter; fail-closed anyway).
    RegisterRefused,
}

impl EstablishRunOutcome {
    /// Map the detailed run result to the coarse carrier outcome. Only `Complete` is an establish
    /// success; everything else fails closed.
    pub(super) fn to_carrier(self) -> establish::EstablishOutcome {
        #[expect(
            clippy::wildcard_enum_match_arm,
            reason = "every outcome that is not Complete is a failed establish; a new partial-success variant would need naming, and until then it fails rather than passes"
        )]
        match self {
            EstablishRunOutcome::Complete => establish::EstablishOutcome::EstablishedComplete,
            _ => establish::EstablishOutcome::EstablishFailed,
        }
    }

    /// snake_case label for the `run_outcome` field of `assay.manifest_establish.v0`. Diagnostic only;
    /// never a verdict. The no-establish case (`not_performed`) is supplied by the caller, not here.
    pub(super) fn as_str(self) -> &'static str {
        match self {
            EstablishRunOutcome::Complete => "complete",
            EstablishRunOutcome::TimedOut => "timed_out",
            EstablishRunOutcome::Partial => "partial",
            EstablishRunOutcome::TransportError => "transport_error",
            EstablishRunOutcome::ErrorResponse => "error_response",
            EstablishRunOutcome::RegisterRefused => "register_refused",
        }
    }
}

/// Drive a proxy-originated, possibly paginated `tools/list` against the upstream child to establish a
/// current complete observation, under one total deadline across all pages (never a per-page timeout).
pub(super) async fn run_establish<W: AsyncWriteExt + Unpin>(
    child_stdin: &mut W,
    registry: &relay_routing::EstablishRegistry,
    observer: &Arc<Mutex<Observer>>,
    id_counter: &std::sync::atomic::AtomicU64,
    budget: std::time::Duration,
    revision: &RequestMetadata,
) -> EstablishRunOutcome {
    use std::sync::atomic::Ordering;
    let deadline = tokio::time::Instant::now() + budget;
    let mut cursor: Option<String> = None;
    let mut pages_received: u32 = 0;
    // A timeout before any page is TimedOut; after at least one page it is Partial.
    let timed_out = |pages: u32| {
        if pages > 0 {
            EstablishRunOutcome::Partial
        } else {
            EstablishRunOutcome::TimedOut
        }
    };
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return timed_out(pages_received);
        }
        let n = id_counter.fetch_add(1, Ordering::Relaxed);
        let id = relay_routing::mint_reserved_id(&n.to_string());
        // Register with the REGISTRY first. No successful registration means no observer mutation.
        let (guard, rx) = match registry.register(id.clone()) {
            Some(pair) => pair,
            None => return EstablishRunOutcome::RegisterRefused,
        };
        let cursor_value = cursor.as_ref().map(|c| Value::String(c.clone()));
        observer.lock().await.on_private_tools_list(
            &Value::String(id.clone()),
            cursor_value.as_ref(),
            revision,
        );
        let mut req = json!({ "jsonrpc": "2.0", "id": id, "method": "tools/list" });
        if let Some(cursor) = &cursor {
            req["params"]["cursor"] = json!(cursor);
        }
        if let RequestMetadata::Present(version) = revision {
            req["params"]["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": version,
                "io.modelcontextprotocol/clientCapabilities": {}
            });
        }
        let line = req.to_string();
        let result = async {
            tokio::time::timeout_at(deadline, forward_line(child_stdin, &line))
                .await
                .map_err(|_| timed_out(pages_received))?
                .map_err(|_| EstablishRunOutcome::TransportError)?;
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return Err(timed_out(pages_received));
            }
            relay_routing::await_establish(rx, deadline - now)
                .await
                .ok_or_else(|| timed_out(pages_received))
        }
        .await;
        drop(guard);
        let resp = match result {
            Ok(value) => value,
            Err(outcome) => {
                observer.lock().await.on_cancelled(&Value::String(id));
                return outcome;
            }
        };
        if resp.get("error").is_some() {
            return EstablishRunOutcome::ErrorResponse;
        }
        let Some((_, next)) = assay_core::mcp::unique_json::live_list_page_for(&resp, revision)
        else {
            return EstablishRunOutcome::ErrorResponse;
        };
        pages_received += 1;
        if let Some(next) = next {
            cursor = Some(next.to_owned());
        } else {
            return if observer.lock().await.latest_page_complete() {
                EstablishRunOutcome::Complete
            } else {
                EstablishRunOutcome::ErrorResponse
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::AtomicU64;
    use tokio::io::{AsyncBufReadExt, BufReader};

    fn tool(name: &str) -> Value {
        json!({"name": name, "description": "d", "inputSchema": {"type": "object"}})
    }

    #[tokio::test]
    async fn run_establish_paginates_to_complete_and_updates_observer() {
        let observer = Arc::new(Mutex::new(Observer::default()));
        let registry = relay_routing::EstablishRegistry::default();
        let counter = AtomicU64::new(1);
        let (mut wr, rd) = tokio::io::duplex(8192);

        let fake_reader = {
            let observer = observer.clone();
            let registry = registry.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(rd).lines();
                let id1 = req_id(&lines.next_line().await.unwrap().unwrap());
                let page1 = json!({
                    "id": id1,
                    "result": {
                        "tools": [tool("github.create_deploy_key")],
                        "nextCursor": "cursor-2"
                    }
                });
                observer.lock().await.on_upstream_response(&page1);
                assert!(registry.resolve(&id1, page1));
                let id2 = req_id(&lines.next_line().await.unwrap().unwrap());
                let page2 = json!({"id": id2, "result": {"tools": [tool("github.list_repos")]}});
                observer.lock().await.on_upstream_response(&page2);
                assert!(registry.resolve(&id2, page2));
            })
        };

        let outcome = run_establish(
            &mut wr,
            &registry,
            &observer,
            &counter,
            std::time::Duration::from_secs(2),
            &RequestMetadata::Absent,
        )
        .await;
        fake_reader.await.unwrap();

        assert_eq!(outcome, EstablishRunOutcome::Complete);
        assert_eq!(
            outcome.to_carrier(),
            establish::EstablishOutcome::EstablishedComplete
        );
        assert!(matches!(
            observer
                .lock()
                .await
                .observed_tool_digest("github.create_deploy_key"),
            super::super::enforce::ObservedToolDigest::Present(_)
        ));
        assert!(!registry.is_pending("assay-establish-1"));
        assert!(!registry.is_pending("assay-establish-2"));
    }

    #[tokio::test]
    async fn run_establish_times_out_fail_closed_and_leaves_no_pending() {
        let observer = Arc::new(Mutex::new(Observer::default()));
        let registry = relay_routing::EstablishRegistry::default();
        let counter = AtomicU64::new(1);
        let (mut wr, _rd) = tokio::io::duplex(8192);

        let outcome = run_establish(
            &mut wr,
            &registry,
            &observer,
            &counter,
            std::time::Duration::from_millis(20),
            &RequestMetadata::Absent,
        )
        .await;

        assert_eq!(outcome, EstablishRunOutcome::TimedOut);
        assert_eq!(
            outcome.to_carrier(),
            establish::EstablishOutcome::EstablishFailed
        );
        assert!(!registry.is_pending("assay-establish-1"));
        let mut observer = observer.lock().await;
        observer.on_private_tools_list(&json!("next"), None, &RequestMetadata::Absent);
        assert!(observer.on_upstream_response(&json!({"id":"next","result":{"tools":[]}})));
    }

    #[tokio::test]
    async fn run_establish_register_refused_does_not_mutate_observer() {
        let observer = Arc::new(Mutex::new(Observer::default()));
        let registry = relay_routing::EstablishRegistry::default();
        let counter = AtomicU64::new(1);
        let (_held, _rx) = registry
            .register("assay-establish-1".to_string())
            .expect("pre-register the colliding id");
        let (mut wr, _rd) = tokio::io::duplex(8192);

        let outcome = run_establish(
            &mut wr,
            &registry,
            &observer,
            &counter,
            std::time::Duration::from_secs(2),
            &RequestMetadata::Absent,
        )
        .await;

        assert_eq!(outcome, EstablishRunOutcome::RegisterRefused);
        assert_eq!(observer.lock().await.observed_list_operations(), 0);
        assert!(registry.is_pending("assay-establish-1"));
    }

    #[tokio::test]
    async fn run_establish_unusable_nextcursor_never_completes() {
        let observer = Arc::new(Mutex::new(Observer::default()));
        let registry = relay_routing::EstablishRegistry::default();
        let counter = AtomicU64::new(1);
        let (mut wr, rd) = tokio::io::duplex(8192);

        let fake_reader = {
            let observer = observer.clone();
            let registry = registry.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(rd).lines();
                let id1 = req_id(&lines.next_line().await.unwrap().unwrap());
                let page = json!({"id": id1, "result": {"tools": [tool("x")], "nextCursor": 7}});
                observer.lock().await.on_upstream_response(&page);
                registry.resolve(&id1, page);
            })
        };

        let outcome = run_establish(
            &mut wr,
            &registry,
            &observer,
            &counter,
            std::time::Duration::from_secs(2),
            &RequestMetadata::Absent,
        )
        .await;
        fake_reader.await.unwrap();

        assert_eq!(outcome, EstablishRunOutcome::ErrorResponse);
        assert!(matches!(
            observer.lock().await.observed_tool_digest("x"),
            super::super::enforce::ObservedToolDigest::NoCompleteManifest
        ));
    }

    #[tokio::test]
    async fn run_establish_write_is_bounded_by_total_deadline() {
        let observer = Arc::new(Mutex::new(Observer::default()));
        let registry = relay_routing::EstablishRegistry::default();
        let counter = AtomicU64::new(1);
        let (mut wr, _rd) = tokio::io::duplex(1);

        let outcome = run_establish(
            &mut wr,
            &registry,
            &observer,
            &counter,
            std::time::Duration::from_millis(20),
            &RequestMetadata::Absent,
        )
        .await;

        assert_eq!(outcome, EstablishRunOutcome::TimedOut);
        assert!(!registry.is_pending("assay-establish-1"));
    }

    fn req_id(line: &str) -> String {
        serde_json::from_str::<Value>(line).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    }
}
