//! Manifest keys that verification accepts but does not check are named, never dropped silently.
//!
//! EVIDENCE-CONTRACT-v1 requires verify to accept unknown keys, and `manifest.json` is not bound
//! into `run_root` or `bundle_id`. So a manifest can carry `"certified": true`, an altered producer
//! field, or a `files` entry for a member the archive does not hold, and still verify. These tests
//! pin that `verify` and `show` say so, and that a bundle Assay wrote prints exactly what it did.

use assay_evidence::bundle::BundleWriter;
use assay_evidence::types::{EvidenceEvent, ProducerMeta};
use assert_cmd::Command;
use chrono::{TimeZone, Utc};
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde_json::Value;
use std::io::{Read, Write};
use std::path::Path;
use tempfile::tempdir;

fn write_bundle(path: &Path) {
    let mut file = std::fs::File::create(path).unwrap();
    let mut writer = BundleWriter::new(&mut file);
    writer.add_event(
        EvidenceEvent::new(
            "assay.test",
            "urn:assay:test",
            "run_keys",
            0,
            serde_json::json!({"step": 1}),
        )
        .with_producer(&ProducerMeta::new("assay-test", "1.0.0"))
        .with_time(Utc.timestamp_opt(1_700_000_000, 0).unwrap()),
    );
    writer.finish().unwrap();
}

/// Rewrite `manifest.json` inside `src` through `edit` and write the archive to `dst`. The manifest
/// is not hashed, so the result still verifies; that is the point under test.
fn edit_manifest(src: &Path, dst: &Path, edit: impl FnOnce(&mut Value)) {
    let mut gz = Vec::new();
    GzDecoder::new(std::fs::File::open(src).unwrap())
        .read_to_end(&mut gz)
        .unwrap();
    let mut archive = tar::Archive::new(gz.as_slice());
    let mut members = Vec::new();
    let mut edit = Some(edit);
    for entry in archive.entries().unwrap() {
        let mut entry = entry.unwrap();
        let name = entry.path().unwrap().to_string_lossy().into_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if name == "manifest.json" {
            let mut manifest: Value = serde_json::from_slice(&bytes).unwrap();
            if let Some(edit) = edit.take() {
                edit(&mut manifest);
            }
            bytes = serde_json::to_vec(&manifest).unwrap();
        }
        members.push((name, bytes));
    }
    let mut out = GzEncoder::new(std::fs::File::create(dst).unwrap(), Compression::default());
    {
        let mut builder = tar::Builder::new(&mut out);
        for (name, bytes) in members {
            let mut header = tar::Header::new_ustar();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_mtime(0);
            header.set_cksum();
            builder
                .append_data(&mut header, name, bytes.as_slice())
                .unwrap();
        }
        builder.finish().unwrap();
    }
    out.finish().unwrap().flush().unwrap();
}

fn forged(dir: &Path) -> std::path::PathBuf {
    let clean = dir.join("clean.tar.gz");
    write_bundle(&clean);
    let out = dir.join("forged.tar.gz");
    edit_manifest(&clean, &out, |m| {
        m["extra_unverified"] = serde_json::json!({"certified": true});
        m["producer"]["certified"] = serde_json::json!(true);
        m["files"]["notes.txt"] =
            serde_json::json!({"path": "notes.txt", "sha256": "sha256:00", "bytes": 0});
    });
    out
}

fn assay(args: &[&str]) -> std::process::Output {
    Command::cargo_bin("assay")
        .unwrap()
        .args(args)
        .output()
        .unwrap()
}

const FORGED_KEYS: &str = "/extra_unverified, /files/notes.txt, /producer/certified";

#[test]
fn verify_names_the_manifest_keys_it_does_not_check() {
    let dir = tempdir().unwrap();
    let bundle = forged(dir.path());
    let out = assay(&["evidence", "verify", bundle.to_str().unwrap()]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "the contract accepts unknown keys: {stderr}"
    );
    assert!(stderr.contains("OK"), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "Unverified manifest keys (accepted, not checked): {FORGED_KEYS}"
        )),
        "{stderr}"
    );
}

/// The stdin arm reports through its own call; it is pinned separately.
#[test]
fn verify_from_stdin_names_the_manifest_keys() {
    let dir = tempdir().unwrap();
    let bundle = forged(dir.path());
    let out = Command::cargo_bin("assay")
        .unwrap()
        .args(["evidence", "verify", "-"])
        .write_stdin(std::fs::read(&bundle).unwrap())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(stderr.contains("Bundle verified (stdin): OK"), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "Unverified manifest keys (accepted, not checked): {FORGED_KEYS}"
        )),
        "{stderr}"
    );
}

#[test]
fn show_names_the_manifest_keys_in_table_and_json() {
    let dir = tempdir().unwrap();
    let bundle = forged(dir.path());
    let table = assay(&["evidence", "show", bundle.to_str().unwrap()]);
    assert!(table.status.success());
    let text = String::from_utf8_lossy(&table.stdout);
    assert!(
        text.contains(&format!("Unverified:  {FORGED_KEYS}")),
        "{text}"
    );

    let json = assay(&[
        "evidence",
        "show",
        "--format",
        "json",
        bundle.to_str().unwrap(),
    ]);
    assert!(json.status.success());
    let doc: Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(
        doc["manifest_unrecognised_keys"],
        serde_json::json!([
            "/extra_unverified",
            "/files/notes.txt",
            "/producer/certified"
        ])
    );
}

/// Control: a bundle Assay wrote prints exactly what it printed before this change.
#[test]
fn an_assay_written_bundle_prints_nothing_new() {
    let dir = tempdir().unwrap();
    let clean = dir.path().join("clean.tar.gz");
    write_bundle(&clean);
    let verify = assay(&["evidence", "verify", clean.to_str().unwrap()]);
    assert!(verify.status.success());
    assert!(!String::from_utf8_lossy(&verify.stderr).contains("Unverified"));
    let table = assay(&["evidence", "show", clean.to_str().unwrap()]);
    assert!(!String::from_utf8_lossy(&table.stdout).contains("Unverified"));
    let json = assay(&[
        "evidence",
        "show",
        "--format",
        "json",
        clean.to_str().unwrap(),
    ]);
    let doc: Value = serde_json::from_slice(&json.stdout).unwrap();
    assert!(doc.get("manifest_unrecognised_keys").is_none(), "{doc}");
}

/// A key is producer-written text. It reaches the terminal sanitised, and JSON pointer escapes
/// `~` and `/` so a key cannot pose as a nested path.
#[test]
fn a_hostile_key_is_escaped_and_sanitised() {
    let dir = tempdir().unwrap();
    let clean = dir.path().join("clean.tar.gz");
    write_bundle(&clean);
    let out = dir.path().join("hostile.tar.gz");
    edit_manifest(&clean, &out, |m| {
        m["a/b~c"] = serde_json::json!(1);
        m["\u{1b}[31mred"] = serde_json::json!(1);
    });
    let json = assay(&[
        "evidence",
        "show",
        "--format",
        "json",
        out.to_str().unwrap(),
    ]);
    let doc: Value = serde_json::from_slice(&json.stdout).unwrap();
    let keys = doc["manifest_unrecognised_keys"]
        .as_array()
        .expect("keys")
        .clone();
    assert!(keys.contains(&serde_json::json!("/a~1b~0c")), "{keys:?}");
    for args in [
        vec!["evidence", "verify", out.to_str().unwrap()],
        vec!["evidence", "show", out.to_str().unwrap()],
    ] {
        let run = assay(&args);
        assert!(run.status.success());
        let mut bytes = run.stdout.clone();
        bytes.extend_from_slice(&run.stderr);
        assert!(
            !bytes.contains(&0x1b),
            "raw ESC reached the terminal for {args:?}"
        );
    }
}

/// `evidence diff` compares each side's unrecognised manifest keys outside `run_root`: a key on
/// one side only is named, though `run_root` is equal and the exit status stays 0.
#[test]
fn diff_names_a_manifest_key_present_on_one_side() {
    let dir = tempdir().unwrap();
    let forged_bundle = forged(dir.path());
    let clean = dir.path().join("clean.tar.gz");
    let out = assay(&[
        "evidence",
        "diff",
        clean.to_str().unwrap(),
        forged_bundle.to_str().unwrap(),
    ]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(stderr.contains("manifest unrecognised keys"), "{stderr}");
    assert!(
        stderr.contains("by content id: run_root equal."),
        "{stderr}"
    );
}
