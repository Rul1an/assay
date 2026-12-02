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

/// Counters together with the one file they are loaded from and saved to.
///
/// The path is fixed when the counters are opened, so a test opens its own under a temporary
/// directory and never reaches the file a real run keeps.
struct Metrics {
    path: PathBuf,
    store: MetricsStore,
}

impl Metrics {
    fn open(path: PathBuf) -> Self {
        let store = load_metrics(&path).unwrap_or_default();
        Self { path, store }
    }

    fn add(&mut self, name: &str, value: u64) {
        *self.store.counters.entry(name.to_string()).or_default() += value;
        save_metrics(&self.path, &self.store);
    }
}

static METRICS: Lazy<Mutex<Metrics>> = Lazy::new(|| Mutex::new(Metrics::open(metrics_path())));

/// Get metrics file path
fn metrics_path() -> PathBuf {
    // Prefer XDG_DATA_HOME, fallback to ~/.local/share/assay
    let base = std::env::var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("/tmp"))
                .join(".local/share")
        });

    base.join("assay").join("metrics.json")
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

    /// The counter tests above must never write where a real run keeps its counters. Run them
    /// again in a child of this test binary whose home and data directories are fresh temporary
    /// ones, then require both to be still empty. The child must name each counter test as passed,
    /// so a filter that selects nothing cannot pass for one that wrote nothing.
    #[test]
    fn counter_tests_leave_the_data_directories_untouched() {
        let scratch = tempfile::tempdir().expect("scratch directory");
        let home = scratch.path().join("home");
        let data_home = scratch.path().join("data");
        fs::create_dir(&home).expect("temporary home");
        fs::create_dir(&data_home).expect("temporary data home");

        let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args(["metrics::tests::test_", "--test-threads=1"])
            .env("HOME", &home)
            .env("XDG_DATA_HOME", &data_home)
            .output()
            .expect("re-run the counter tests");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "counter tests failed in the child:\n{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        for name in ["test_increment", "test_add"] {
            assert!(
                stdout.contains(&format!("test metrics::tests::{name} ... ok")),
                "the child did not run {name}:\n{stdout}"
            );
        }
        for dir in [&home, &data_home] {
            let written: Vec<_> = fs::read_dir(dir)
                .expect("read temporary directory")
                .map(|entry| entry.expect("directory entry").path())
                .collect();
            assert!(
                written.is_empty(),
                "the counter tests wrote into {}: {written:?}",
                dir.display()
            );
        }
    }
}
