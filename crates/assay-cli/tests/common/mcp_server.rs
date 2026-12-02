//! The `assay-mcp-server` binary for tests in this crate that drive it as a subprocess.
//!
//! Moved here from `e2e_mcp_wrap_assert_cmd` unchanged, so a second test that spawns the server
//! asks Cargo for it the same way instead of carrying a copy that could drift.

use anyhow::Context;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use super::{cargo_bin, strip_cargo_crate_env};

/// Path to a freshly built `assay-mcp-server` binary.
///
/// Cargo only injects `CARGO_BIN_EXE_*` for bins declared in the *same* package,
/// and `assay-mcp-server` is a separate workspace member — so there is no env var
/// to read here. The previous approach guessed at `<workspace>/target/debug/
/// assay-mcp-server` and asserted the path existed, which fails on a tree that
/// has never built the server, reading as a test failure rather than as a
/// missing build step. It also could not tell a current binary from a stale one
/// left over by an older tree.
///
/// Instead, ask Cargo to build it and to report where it put it. Cargo owns the
/// staleness computation, so this also covers changes in transitive dependencies
/// such as `assay-core` that an mtime comparison against `assay-mcp-server/src`
/// would miss. On an already-current tree this is a no-op freshness check.
///
/// Building the current binary is only half of it: a test also has to *notice*
/// when the wrong one is on the other end. It used not to. The deny fixtures
/// asserted verdicts the proxy reaches before dispatching upstream, so they
/// passed against anything spawnable, `/usr/bin/true` included — the upstream
/// needed neither to speak the protocol nor to read a byte. Every test in this
/// file now makes the wrapped server answer for itself, the deny fixtures via
/// [`assert_upstream_is_the_real_server`], which is where that argument is
/// written down. A stale or wrong binary now fails here.
///
/// Panics (never skips) if the build fails: a skipped e2e test that reads as
/// green is a worse failure than a loud one.
// `golden_runner` shares `common` and never builds the server; this is the module's entry point.
#[allow(dead_code)]
pub fn assay_mcp_server_bin() -> PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| build_assay_mcp_server().expect("build assay-mcp-server for e2e wrap tests"))
        .clone()
}

/// Where the parent build put its artifacts: the cross-compilation target triple
/// if there is one, and the profile directory.
///
/// Build the nested binary into the same place, so `cargo test --release` does
/// not trigger a second full dependency build in the other profile, and a
/// cross-compiled parent does not get a host binary on the other end of the pipe.
///
/// The artifact root comes from `CARGO_TARGET_TMPDIR`, which Cargo sets to
/// `<target-dir>/[<triple>/]tmp` for integration tests. Its parent is therefore
/// exactly the directory holding the profile directories: absolute, and — the
/// property that matters here — independent of any current working directory.
///
/// Two earlier attempts got this wrong in opposite directions, so the reason is
/// worth writing down. Reading `CARGO_TARGET_DIR` and canonicalising it resolves
/// a relative value against *this test's* cwd, the package root. Asking
/// `cargo metadata` resolves it against whatever cwd that call is made from.
/// Each is correct only when the parent cargo happened to be invoked from the
/// matching directory, and each silently drops the triple when it was not —
/// building a host binary while the test runs a cross-compiled one, which is the
/// exact failure this function exists to prevent. `CARGO_TARGET_TMPDIR` carries
/// no such precondition, and it also reflects `--target-dir`, a per-invocation
/// flag that `cargo metadata` cannot see at all.
///
/// Whether the last component of that root is a triple is settled against
/// `rustc --print target-list`, not by pattern-matching a directory name. The
/// only false positive is a target directory named exactly like a rustc target.
fn target_and_profile() -> (Option<String>, String) {
    let bin_exe = Path::new(env!("CARGO_BIN_EXE_assay"));
    // `debug` is the fallback rather than an error: a wrong profile costs build
    // time, and no reading of this path should turn into a test failure.
    let profile_only = || {
        (
            None,
            bin_exe
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("debug")
                .to_owned(),
        )
    };

    let Some(artifact_root) = Path::new(env!("CARGO_TARGET_TMPDIR")).parent() else {
        return profile_only();
    };
    // Both paths come from Cargo in the same run, so they already agree;
    // canonicalise anyway rather than let a lexical mismatch drop the triple.
    let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let (canon_bin, canon_root) = (canon(bin_exe), canon(artifact_root));
    let Ok(rel) = canon_bin.strip_prefix(&canon_root) else {
        return profile_only();
    };

    // `rel` is `<profile>/assay`: the artifact root has already absorbed the triple.
    let mut components: Vec<_> = rel
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .collect();
    components.pop(); // the file name
    let [profile] = components[..] else {
        return profile_only();
    };

    let triple = artifact_root
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| is_rustc_target(n))
        .map(str::to_owned);
    (triple, profile.to_owned())
}

/// Whether `name` is a target triple rustc knows, rather than someone's choice of
/// directory name. One `rustc --print target-list` per test process, and only
/// when the name could plausibly be a triple at all.
fn is_rustc_target(name: &str) -> bool {
    if !name.contains('-') {
        return false;
    }
    static TARGETS: OnceLock<Vec<String>> = OnceLock::new();
    TARGETS
        .get_or_init(|| {
            let rustc = option_env!("RUSTC").unwrap_or("rustc");
            Command::new(rustc)
                .args(["--print", "target-list"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| {
                    String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default()
        })
        .iter()
        .any(|t| t == name)
}

fn build_assay_mcp_server() -> anyhow::Result<PathBuf> {
    // crates/assay-cli -> crates -> workspace root
    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .context("failed to resolve workspace root from CARGO_MANIFEST_DIR")?;

    let (target_triple, profile_dir) = target_and_profile();

    let cargo = cargo_bin();
    let mut cmd = Command::new(cargo);
    cmd.current_dir(workspace_root).args([
        "build",
        "-p",
        "assay-mcp-server",
        "--bin",
        "assay-mcp-server",
        // The parent resolved the graph already; a test has no business editing
        // Cargo.lock. `cargo test --locked` (ci.yml) would otherwise not extend
        // its guarantee to the build this test performs.
        "--locked",
    ]);
    if let Some(triple) = &target_triple {
        cmd.args(["--target", triple]);
    }
    if profile_dir != "debug" {
        cmd.args(["--profile", &profile_dir]);
    }
    // json on stdout for the artifact path, human-readable diagnostics on stderr.
    cmd.arg("--message-format=json-render-diagnostics");
    strip_cargo_crate_env(&mut cmd);

    let out = cmd
        .output()
        .with_context(|| format!("failed to run `{cargo} build -p assay-mcp-server`"))?;
    if !out.status.success() {
        anyhow::bail!(
            "`cargo build -p assay-mcp-server` failed with status {}.\n\
             The e2e wrap tests drive the real server binary; run it yourself to \
             see the errors:\n    cargo build -p assay-mcp-server\n--- cargo stderr ---\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // Take the `executable` of the bin artifact. Cargo emits this for fresh
    // (already up-to-date) units too, so it is authoritative either way.
    let executable = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|msg| {
            msg["reason"] == "compiler-artifact" && msg["target"]["name"] == "assay-mcp-server"
        })
        .filter_map(|msg| msg["executable"].as_str().map(PathBuf::from))
        .next_back()
        .context(
            "`cargo build -p assay-mcp-server` reported no bin artifact; \
             has the `assay-mcp-server` bin target been renamed or removed?",
        )?;

    Ok(executable)
}
