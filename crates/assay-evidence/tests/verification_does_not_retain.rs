//! Verification answers yes or no without holding the events stream.
//!
//! `BundleReader::open` verifies *and* retains `events.ndjson` in full so a caller can iterate it.
//! That is its job. The defect was that callers needing only the answer used it anyway: `assay
//! evidence verify`, `evidence diff`'s baseline check and `evidence attest` all opened a reader,
//! took nothing or only the manifest, and dropped the rest. On a 5.7 MB bundle whose events
//! decompress to roughly half a gigabyte that cost 530 MB of peak RSS against the stdin path's 33
//! MB — same bytes, same limits, sixteen times the residency, decided by whether the argument was
//! a path or a dash.
//!
//! The retention is bounded only by `max_events_bytes` (500 MiB), five times `max_bundle_bytes`.
//! A stream bound and a residency bound are different quantities, and the gap between them is the
//! whole defect — the same shape as counting lines where events were meant.
//!
//! A comment saying "verification does not retain" would go stale the first time someone routed a
//! verify-only path back through the reader, and nothing would notice. This measures it instead:
//! a counting allocator records peak live bytes across a verification, and the assertion is that
//! the peak stays far below the decompressed size. It is a property of the call, not of a call
//! site, so it holds for every caller that reaches it.

use assay_evidence::bundle::{verify_bundle_with_limits, BundleWriter, VerifyLimits};
use assay_evidence::types::EvidenceEvent;
use serde_json::json;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Tracks live bytes and the high-water mark.
///
/// Deliberately not a sampling profiler: peak RSS is a residency measure the OS may compress or
/// evict under pressure, which is why the same binary reported 198 MB and 332 MB across two debug
/// runs of the original defect. Counting allocations is exact and reproducible.
struct Counting;

static ALLOCATED: AtomicUsize = AtomicUsize::new(0);
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every method forwards to `System` unchanged and only adds relaxed atomic counters
// around it, so allocation behaviour is the system allocator's. The workspace denies unsafe code;
// this is a test-only measurement harness that never ships, and the alternative is a comment
// claiming the property instead of a test measuring it — which is the failure this file exists to
// prevent. Scoped to the impl, as `assay-core::incident` and `assay-monitor::events` scope theirs.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = System.alloc(layout);
        if !p.is_null() {
            ALLOCATED.fetch_add(layout.size(), Ordering::Relaxed);
            let live = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK.fetch_max(live, Ordering::Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // Saturating: allocations made before a measurement window are freed inside it, and a
        // wrapping counter turns that into a peak of usize::MAX rather than a small number.
        let _ = LIVE.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
            Some(v.saturating_sub(layout.size()))
        });
        System.dealloc(ptr, layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let p = System.realloc(ptr, layout, new_size);
        if !p.is_null() {
            ALLOCATED.fetch_add(new_size, Ordering::Relaxed);
            if new_size >= layout.size() {
                let live = LIVE.fetch_add(new_size - layout.size(), Ordering::Relaxed) + new_size
                    - layout.size();
                PEAK.fetch_max(live, Ordering::Relaxed);
            } else {
                // Saturating for the same reason `dealloc` is: an invariant enforced in one of
                // two places is one refactor away from the usize::MAX peak the comment warns of.
                let _ = LIVE.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                    Some(v.saturating_sub(layout.size() - new_size))
                });
            }
        }
        p
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// A bundle that is small on disk and large decompressed, which is the shape that made the
/// retention visible. Highly compressible filler, so the archive stays a few megabytes.
fn compressible_bundle(events: u64) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut w = BundleWriter::new(&mut out);
        let filler = "a".repeat(5_000);
        for seq in 0..events {
            w.add_event(EvidenceEvent::new(
                "assay.retention.probe",
                "urn:assay:retention",
                "run_retention_0001",
                seq,
                json!({"seq": seq, "filler": filler}),
            ));
        }
        w.finish().expect("write bundle");
    }
    out
}

/// Both halves in one test, deliberately.
///
/// They were two, and review found the consequence: `#[global_allocator]` observes every thread,
/// libtest runs tests concurrently, and each half reset the shared high-water mark with a store
/// that *lowers* it. That produced a ~60% failure rate on the very commit whose message reported
/// the suite green — and the same shared state reads the other way too, so the guard could pass
/// while the defect it exists to catch was present. A measurement that can be clobbered by another
/// thread is not a measurement, and locking would only work if both windows held the lock for
/// their whole body, which is one test wearing two names.
#[test]
fn verification_streams_where_the_reader_retains() {
    // Use the same exclusive measurement window as the peak checks below.
    check_json_parent_path_allocations();

    // 4k events x ~5 KB is about 20 MB decompressed. The assertion is a ratio, so this is exactly
    // as decisive as 20k was and costs a fifth of the wall time; the earlier size made this file
    // 95% of the crate's test duration.
    let bundle = compressible_bundle(4_000);
    let on_disk = bundle.len();

    // Verification: peak must stay far below the decompressed events.
    let baseline = LIVE.load(Ordering::Relaxed);
    PEAK.store(baseline, Ordering::Relaxed);

    let result = verify_bundle_with_limits(bundle.as_slice(), VerifyLimits::default())
        .expect("the bundle must verify");
    assert_eq!(result.event_count, 4_000);

    let verify_peak = PEAK.load(Ordering::Relaxed).saturating_sub(baseline);
    let decompressed = result.manifest.files["events.ndjson"].bytes as usize;

    // Generous on purpose: this pins "does not hold the stream", not a byte budget a harmless
    // refactor would have to chase. Retaining would put the peak at or above `decompressed`.
    let ceiling = decompressed / 4;
    assert!(
        verify_peak < ceiling,
        "verification held {verify_peak} bytes at peak for a bundle whose events decompress to \
         {decompressed} bytes ({on_disk} on disk). Anything near the decompressed size means the \
         events stream is being retained — check whether a caller was routed through \
         `BundleReader::open`, which retains by design, where `verify_bundle` would do."
    );

    // The reader is *allowed* to retain — that is what it is for. Pinning both sides in sequence
    // keeps the assertion above from being read as "nothing may allocate", which would invite
    // someone to weaken the reader instead of routing around it.
    let baseline = LIVE.load(Ordering::Relaxed);
    PEAK.store(baseline, Ordering::Relaxed);

    let reader = assay_evidence::bundle::BundleReader::open(bundle.as_slice())
        .expect("the bundle must open");
    let retained = reader.events_raw().len();
    let reader_peak = PEAK.load(Ordering::Relaxed).saturating_sub(baseline);

    assert!(
        reader_peak >= retained,
        "the reader is documented to load events into memory ({retained} bytes here) but peaked at \
         {reader_peak}. If it has become streaming, the retention question is answered and this \
         test's rationale needs rewriting rather than deleting."
    );
    drop(reader);

    // Same process-wide counters: a second `#[test]` would race this one. The discard path is
    // the remaining untrusted shape — manifest plus event ceilings, no `events_content`.
    let baseline = LIVE.load(Ordering::Relaxed);
    PEAK.store(baseline, Ordering::Relaxed);

    let info = assay_evidence::bundle::BundleInfo::peek_and_bound_events(
        bundle.as_slice(),
        VerifyLimits::default(),
    )
    .expect("peek_and_bound_events must apply event ceilings");
    assert_eq!(info.manifest.event_count, 4_000);

    let peek_peak = PEAK.load(Ordering::Relaxed).saturating_sub(baseline);
    assert!(
        peek_peak < ceiling,
        "peek_and_bound_events held {peek_peak} bytes at peak for a bundle whose events decompress \
         to {decompressed} bytes ({on_disk} on disk). That is the retain path — the caller asked \
         only for the manifest and the event ceilings, not events_content."
    );

    let mut tight = VerifyLimits::for_retained_events();
    tight.max_events_bytes = 1_000_000;
    let baseline = LIVE.load(Ordering::Relaxed);
    PEAK.store(baseline, Ordering::Relaxed);
    let err = assay_evidence::bundle::BundleReader::open_with_limits(bundle.as_slice(), tight);
    assert!(
        err.is_err(),
        "a 1 MiB events ceiling must refuse a bundle whose events decompress to {decompressed} bytes"
    );
    let tight_peak = PEAK.load(Ordering::Relaxed).saturating_sub(baseline);
    assert!(
        tight_peak < ceiling,
        "tight-limit open held {tight_peak} bytes at peak ({decompressed} decompressed). Ignoring \
         max_events_bytes and retaining under the 500 MiB default is the defect this pins."
    );
}

#[test]
fn retained_event_limits_are_tighter_than_the_default() {
    let default = VerifyLimits::default();
    let retain = VerifyLimits::for_retained_events();
    assert!(
        retain.max_events_bytes < default.max_events_bytes,
        "for_retained_events must choose a tighter residency ceiling than the 500 MiB default"
    );
    assert_eq!(
        retain.max_events_bytes, default.max_bundle_bytes,
        "the retain ceiling is the compressed-bundle ceiling, not a second invented number"
    );

    let capped = VerifyLimits::for_retained_events_capped(4);
    assert_eq!(capped.max_events, 4);
    assert!(
        capped.max_events_bytes < retain.max_events_bytes,
        "a small event cap must also shrink max_events_bytes so open cannot hold the retain ceiling"
    );
}

fn check_json_parent_path_allocations() {
    use assay_evidence::json_strict::{validate_json_strict, StrictJsonError};
    // Count allocation traffic, not elapsed time. Include empty objects as well as scalars.
    let input = format!(r#"{{"{}":[{}0]}}"#, "k".repeat(8192), "0,{},".repeat(1024));
    let before = ALLOCATED.load(Ordering::Relaxed);
    validate_json_strict(&input).unwrap();
    let allocated = ALLOCATED.load(Ordering::Relaxed) - before;
    assert!(
        allocated < 1024 * 1024,
        "parent path allocation traffic: {allocated}"
    );
    let err = validate_json_strict(r#"{"a":[{"x":0},{"b":{"x":1,"x":2}}]}"#).unwrap_err();
    assert!(
        matches!(err, StrictJsonError::DuplicateKey { key, path } if key == "x" && path == "/a/1/b")
    );
}
