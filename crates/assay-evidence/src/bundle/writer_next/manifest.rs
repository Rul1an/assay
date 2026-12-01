use crate::types::ProducerMeta;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Bundle manifest (first file in archive).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Manifest {
    /// Schema version (always 1 for v1 contract)
    pub schema_version: u32,
    /// Bundle ID (equals run_root for v1)
    pub bundle_id: String,
    /// Producer metadata
    pub producer: ProducerMeta,
    /// Run identifier
    pub run_id: String,
    /// Total event count
    pub event_count: usize,
    /// Deterministic run-root digest
    pub run_root: String,
    /// Algorithm specifications
    pub algorithms: AlgorithmMeta,
    /// File metadata (hash + size)
    pub files: BTreeMap<String, FileMeta>,
}

/// Algorithm metadata for verification.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AlgorithmMeta {
    /// Canonicalization scheme
    pub canon: String,
    /// Hash algorithm
    pub hash: String,
    /// Run root computation
    pub root: String,
}

impl Default for AlgorithmMeta {
    fn default() -> Self {
        Self {
            canon: "jcs-rfc8785".into(),
            hash: "sha256".into(),
            root: "sha256(concat(content_hash + \"\\n\"))".into(),
        }
    }
}

/// File metadata within bundle.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FileMeta {
    /// Relative path within archive
    pub path: String,
    /// SHA-256 hash with prefix
    pub sha256: String,
    /// Size in bytes
    pub bytes: u64,
}

/// Keys `schema_version` 1 defines, per object. `known_keys_are_exactly_the_struct_fields` fails
/// when a struct gains, loses or renames a field without these lists following.
const MANIFEST_KEYS: &[&str] = &[
    "schema_version",
    "bundle_id",
    "producer",
    "run_id",
    "event_count",
    "run_root",
    "algorithms",
    "files",
];
const PRODUCER_KEYS: &[&str] = &["name", "version", "git"];
const ALGORITHM_KEYS: &[&str] = &["canon", "hash", "root"];
const FILE_META_KEYS: &[&str] = &["path", "sha256", "bytes"];
/// The one archive member a v1 manifest describes in `files`.
const DESCRIBED_FILES: &[&str] = &["events.ndjson"];

/// Manifest keys that verification accepts but does not check, as sorted RFC 6901 JSON pointers.
///
/// EVIDENCE-CONTRACT-v1 requires verify to accept unknown keys, and `manifest.json` is bound into
/// neither `run_root` nor `bundle_id`, so whatever these keys claim is unverified. A `files` entry
/// for any member other than `events.ndjson` is listed too: a v1 archive holds no such member and
/// nothing checks the entry. Every bundle Assay writes yields an empty list.
///
/// Errors only when the text is not a JSON object; the verifier has refused such a manifest first.
pub fn unrecognised_manifest_keys(manifest_json: &str) -> anyhow::Result<Vec<String>> {
    let value: serde_json::Value = serde_json::from_str(manifest_json)?;
    let top = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("manifest.json is not a JSON object"))?;
    let mut out = Vec::new();
    unknown_in(top, MANIFEST_KEYS, "", &mut out);
    if let Some(serde_json::Value::Object(producer)) = top.get("producer") {
        unknown_in(producer, PRODUCER_KEYS, "/producer", &mut out);
    }
    if let Some(serde_json::Value::Object(algorithms)) = top.get("algorithms") {
        unknown_in(algorithms, ALGORITHM_KEYS, "/algorithms", &mut out);
    }
    if let Some(serde_json::Value::Object(files)) = top.get("files") {
        for (name, meta) in files {
            let at = format!("/files/{}", pointer_token(name));
            if !DESCRIBED_FILES.contains(&name.as_str()) {
                out.push(at);
            } else if let serde_json::Value::Object(meta) = meta {
                unknown_in(meta, FILE_META_KEYS, &at, &mut out);
            }
        }
    }
    out.sort();
    Ok(out)
}

fn unknown_in(
    object: &serde_json::Map<String, serde_json::Value>,
    known: &[&str],
    at: &str,
    out: &mut Vec<String>,
) {
    for key in object.keys() {
        if !known.contains(&key.as_str()) {
            out.push(format!("{at}/{}", pointer_token(key)));
        }
    }
}

/// RFC 6901 escaping: `~` becomes `~0` and `/` becomes `~1`, so a key cannot pose as a path.
fn pointer_token(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

#[cfg(test)]
mod unrecognised_key_tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Compiles only while every field is named, so a new field is a build error here first.
    #[allow(dead_code)]
    fn every_field_is_named(m: &Manifest, p: &ProducerMeta, a: &AlgorithmMeta, f: &FileMeta) {
        let Manifest {
            schema_version: _,
            bundle_id: _,
            producer: _,
            run_id: _,
            event_count: _,
            run_root: _,
            algorithms: _,
            files: _,
        } = m;
        let ProducerMeta {
            name: _,
            version: _,
            git: _,
        } = p;
        let AlgorithmMeta {
            canon: _,
            hash: _,
            root: _,
        } = a;
        let FileMeta {
            path: _,
            sha256: _,
            bytes: _,
        } = f;
    }

    fn keys(value: &serde_json::Value) -> BTreeSet<String> {
        value.as_object().unwrap().keys().cloned().collect()
    }

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    fn full_manifest() -> Manifest {
        let mut files = BTreeMap::new();
        files.insert(
            "events.ndjson".to_string(),
            FileMeta {
                path: "events.ndjson".into(),
                sha256: "sha256:00".into(),
                bytes: 1,
            },
        );
        Manifest {
            schema_version: 1,
            bundle_id: "sha256:aa".into(),
            producer: ProducerMeta {
                name: "p".into(),
                version: "1".into(),
                git: Some("g".into()),
            },
            run_id: "r".into(),
            event_count: 1,
            run_root: "sha256:aa".into(),
            algorithms: AlgorithmMeta::default(),
            files,
        }
    }

    /// The lists name exactly what the structs serialize, renames included.
    #[test]
    fn known_keys_are_exactly_the_struct_fields() {
        let value = serde_json::to_value(full_manifest()).unwrap();
        assert_eq!(keys(&value), set(MANIFEST_KEYS));
        assert_eq!(keys(&value["producer"]), set(PRODUCER_KEYS));
        assert_eq!(keys(&value["algorithms"]), set(ALGORITHM_KEYS));
        assert_eq!(keys(&value["files"]["events.ndjson"]), set(FILE_META_KEYS));
        let text = serde_json::to_string(&full_manifest()).unwrap();
        assert!(unrecognised_manifest_keys(&text).unwrap().is_empty());
    }

    #[test]
    fn every_level_reports_its_own_unknown_keys() {
        let mut value = serde_json::to_value(full_manifest()).unwrap();
        value["certified"] = serde_json::json!(true);
        value["producer"]["signed_by"] = serde_json::json!("x");
        value["algorithms"]["note"] = serde_json::json!("x");
        value["files"]["events.ndjson"]["mode"] = serde_json::json!(420);
        value["files"]["other.bin"] = serde_json::json!({});
        let found = unrecognised_manifest_keys(&value.to_string()).unwrap();
        assert_eq!(
            found,
            vec![
                "/algorithms/note",
                "/certified",
                "/files/events.ndjson/mode",
                "/files/other.bin",
                "/producer/signed_by",
            ]
        );
    }

    #[test]
    fn keys_are_escaped_as_json_pointers() {
        let mut value = serde_json::to_value(full_manifest()).unwrap();
        value["a/b~c"] = serde_json::json!(1);
        assert_eq!(
            unrecognised_manifest_keys(&value.to_string()).unwrap(),
            vec!["/a~1b~0c"]
        );
    }

    #[test]
    fn a_non_object_manifest_is_an_error_not_an_empty_list() {
        assert!(unrecognised_manifest_keys("[]").is_err());
        assert!(unrecognised_manifest_keys("not json").is_err());
    }
}
