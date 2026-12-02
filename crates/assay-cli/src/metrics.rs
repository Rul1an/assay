// ============================================================================
// metrics.rs — Privacy-Safe Local Metrics (PR6)
// ============================================================================

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};

/// Metrics store (counters only, no PII)
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct MetricsStore {
    pub counters: HashMap<String, u64>,
    #[serde(default)]
    pub version: u32,
}

/// Counters together with the one file they are loaded from and saved to, if any.
///
/// The path is fixed when the counters are opened, so a test opens its own under a temporary
/// directory and never reaches the file a real run keeps. Counters without a file are never loaded
/// or saved.
struct Metrics {
    path: Option<PathBuf>,
    store: MetricsStore,
}

impl Metrics {
    fn open(path: PathBuf) -> Self {
        let store = load_metrics(&path).unwrap_or_default();
        Self {
            path: Some(path),
            store,
        }
    }

    /// Counters that are kept in memory only.
    fn in_memory() -> Self {
        Self {
            path: None,
            store: MetricsStore::default(),
        }
    }

    /// The process-wide counters: kept in `<data home>/assay/metrics.json`, except in this crate's
    /// own unit tests, where they are kept in memory only, so nothing a unit test does through
    /// `increment`, `add` or `get_all` loads or saves a file.
    ///
    /// `cfg!(test)` rather than `#[cfg(test)]`: both branches are compiled, type-checked and
    /// visible to static analysis in every build, and only which one runs differs.
    fn process_wide() -> Self {
        if cfg!(test) {
            Self::in_memory()
        } else {
            Self::open(metrics_path())
        }
    }

    fn add(&mut self, name: &str, value: u64) {
        *self.store.counters.entry(name.to_string()).or_default() += value;
        if let Some(path) = &self.path {
            save_metrics(path, &self.store);
        }
    }
}

static METRICS: Lazy<Mutex<Metrics>> = Lazy::new(|| Mutex::new(Metrics::process_wide()));

/// Where the process-wide counters of a real run are kept: `<data home>/assay/metrics.json`.
fn metrics_path() -> PathBuf {
    data_home().join("assay").join("metrics.json")
}

/// The user's data directory: `XDG_DATA_HOME`, else `~/.local/share`.
fn data_home() -> PathBuf {
    std::env::var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("/tmp"))
                .join(".local/share")
        })
}

/// Load metrics from disk
fn load_metrics(path: &Path) -> Option<MetricsStore> {
    let content = fs::read_to_string(path).ok()?;
    serde_json::from_str(&content).ok()
}

/// Save metrics to disk (atomic write)
fn save_metrics(path: &Path, store: &MetricsStore) {
    // Create parent directory
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    // Atomic write: temp file (same dir) + fsync + rename
    let temp_path = path.with_extension("json.tmp");

    if let Ok(content) = serde_json::to_string_pretty(store) {
        // Use File for explicit sync
        if let Ok(mut file) = fs::File::create(&temp_path) {
            use std::io::Write;
            if file.write_all(content.as_bytes()).is_ok() {
                // SOTA: fsync to ensure data hits disk before rename
                let _ = file.sync_all();
                drop(file); // Close before rename (Windows compat)
                let _ = fs::rename(&temp_path, path);
            }
        }
    }
}

/// Increment a counter by 1
pub fn increment(name: &str) {
    add(name, 1);
}

/// Add value to a counter
pub fn add(name: &str, value: u64) {
    if let Ok(mut metrics) = METRICS.lock() {
        metrics.add(name, value);
    }
}

/// Get current metrics (for doctor output)
pub fn get_all() -> HashMap<String, u64> {
    METRICS
        .lock()
        .map(|m| m.store.counters.clone())
        .unwrap_or_default()
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// Counters opened on a file under a fresh temporary directory, never the real data directory.
    fn temporary_metrics() -> (tempfile::TempDir, PathBuf, Metrics) {
        let dir = tempfile::tempdir().expect("temporary metrics directory");
        let path = dir.path().join("assay").join("metrics.json");
        let metrics = Metrics::open(path.clone());
        (dir, path, metrics)
    }

    #[test]
    fn test_increment() {
        let (_dir, path, mut metrics) = temporary_metrics();
        metrics.add("test_counter", 1);
        metrics.add("test_counter", 1);
        assert_eq!(metrics.store.counters.get("test_counter"), Some(&2));
        // Saved where the counters were opened, and read back from there.
        let reopened = Metrics::open(path);
        assert_eq!(reopened.store.counters.get("test_counter"), Some(&2));
    }

    #[test]
    fn test_add() {
        let (_dir, path, mut metrics) = temporary_metrics();
        metrics.add("test_add", 5);
        metrics.add("test_add", 3);
        assert_eq!(metrics.store.counters.get("test_add"), Some(&8));
        let reopened = Metrics::open(path);
        assert_eq!(reopened.store.counters.get("test_add"), Some(&8));
    }

    /// The process-wide counters of a unit test are kept in memory only: they are backed by no
    /// file, so nothing a unit test does through `increment`, `add` or `get_all` loads or saves
    /// one, in the user's data directory or anywhere else.
    #[test]
    fn process_wide_counters_are_kept_in_memory_under_test() {
        // Checked before anything is added, so a store that is backed by a file fails here
        // without having saved to it.
        let backing_file = METRICS.lock().expect("process-wide metrics").path.clone();
        assert_eq!(
            backing_file, None,
            "the process-wide counters of a unit test are backed by a file"
        );
        // They still count.
        add("process_wide_in_memory_probe", 2);
        assert_eq!(get_all().get("process_wide_in_memory_probe"), Some(&2));
    }
}
