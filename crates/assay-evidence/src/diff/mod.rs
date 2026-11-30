pub mod engine;

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct BundleSummary {
    pub run_id: String,
    pub event_count: usize,
    pub run_root: String,
    pub time_range: Option<(String, String)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiffSet {
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

impl DiffSet {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DiffSummary {
    pub event_count_delta: i64,
    pub duration_delta: Option<String>,
}

/// One retained event, named by the content id verification recomputed for it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct EventRef {
    pub content_hash: String,
    #[serde(rename = "type")]
    pub type_: String,
    pub seq: u64,
}

/// Whole-record comparison of the retained verified events (#3037).
///
/// `run_root_equal` compares the two verified manifests. `run_root` binds the ordered sequence of
/// per-event content ids, so unequal roots are a sound witness that the retained events differ
/// and equal roots that they do not. `added` / `removed` name the content ids present on one side
/// only, in sequence order; both empty with `run_root_equal == false` means the same events in a
/// different order or multiplicity.
#[derive(Debug, Clone, Serialize)]
pub struct EventDiff {
    pub run_root_equal: bool,
    pub added: Vec<EventRef>,
    pub removed: Vec<EventRef>,
}

impl EventDiff {
    pub fn is_empty(&self) -> bool {
        self.run_root_equal && self.added.is_empty() && self.removed.is_empty()
    }
}

/// The subject-projection report. Kept field-stable: it is exhaustively constructible through the
/// public API, so a new field is a major release. The whole-record comparison lives beside it in
/// [`BundleComparison`].
#[derive(Debug, Clone, Serialize)]
pub struct DiffReport {
    pub baseline: BundleSummary,
    pub candidate: BundleSummary,
    pub summary: DiffSummary,
    pub network: DiffSet,
    pub filesystem: DiffSet,
    pub processes: DiffSet,
}

impl DiffReport {
    /// True when every subject projection is unchanged. This says nothing about the retained
    /// events outside those projections; [`BundleComparison::is_empty`] does.
    pub fn is_empty(&self) -> bool {
        self.network.is_empty() && self.filesystem.is_empty() && self.processes.is_empty()
    }
}

/// The three layers of a bundle comparison: the projection report, the retained events by content
/// id, and the values outside `run_root` compared by value. `#[non_exhaustive]` from the start so a
/// next layer is a minor release.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct BundleComparison {
    #[serde(flatten)]
    pub report: DiffReport,
    pub retained_events: EventDiff,
    pub outside_run_root: OutsideRunRoot,
}

/// Event fields outside `run_root` that the diff compares by value, per retained content id.
///
/// With [`OUTSIDE_RUN_ROOT_NOT_COMPARED`] this is exactly the unbound set the content-hash
/// inventory enumerates; `tests/content_hash_field_inventory.rs` holds the two lists to it.
pub const OUTSIDE_RUN_ROOT_COMPARED: &[&str] = &[
    "source",
    "assayproducer",
    "assayproducerversion",
    "assaygit",
    "assaypolicyid",
    "assaypii",
    "assaysecrets",
    "assaysemanticdigest",
    "assaydigestprofile",
];

/// Event fields outside `run_root` the diff does not compare. Run identity, event time and trace
/// context differ between any two honest runs, so comparing them would report every pair as
/// different; the content hash is the match key itself.
pub const OUTSIDE_RUN_ROOT_NOT_COMPARED: &[&str] = &[
    "assaycontenthash",
    "id",
    "time",
    "assayrunid",
    "assayseq",
    "traceparent",
    "tracestate",
];

/// Values outside `run_root` that differ between the two bundles.
///
/// Compared by value and never authenticated: equal values mean equal claims, not true ones, and
/// a producer that copies the baseline's values passes. `differing` lists `manifest producer` and
/// `manifest unrecognised keys` first when they differ, then the event fields from
/// [`OUTSIDE_RUN_ROOT_COMPARED`] whose set of values differs for any content id retained on both
/// sides, sorted. It is serialized even when empty.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct OutsideRunRoot {
    pub differing: Vec<String>,
}

impl OutsideRunRoot {
    /// True when no compared value differs.
    pub fn is_empty(&self) -> bool {
        self.differing.is_empty()
    }
}

impl BundleComparison {
    /// True only when the retained events compare equal by `run_root` and content id and every
    /// subject projection is unchanged. It does not consult [`Self::outside_run_root`]: values
    /// outside `run_root` are unauthenticated claims reported beside the result, not part of it. A projection can be equal while the record differs; the
    /// record cannot be equal while a projection differs, because subjects are hash-bound.
    pub fn is_empty(&self) -> bool {
        self.retained_events.is_empty() && self.report.is_empty()
    }
}
