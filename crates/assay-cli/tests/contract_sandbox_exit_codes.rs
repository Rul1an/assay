//! The exit codes of `assay sandbox`, as `docs/reference/cli/sandbox.md` gives them.
//!
//! The command's own exit code is passed on, so a number alone does not say where it came from.
//! Where a code has to come from Assay, the command here would exit 0, and it would print a marker
//! if it ran.
#![cfg(unix)]

use assert_cmd::Command;
use std::process::Output;
use tempfile::TempDir;

fn sandbox(dir: &TempDir, options: &[&str], command: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_assay"))
        .current_dir(dir.path())
        .env("HOME", dir.path())
        .arg("sandbox")
        .args(options)
        .arg("--")
        .args(command)
        .output()
        .unwrap()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn the_exit_code_of_the_command_is_passed_on() {
    let dir = TempDir::new().unwrap();
    for options in [&[][..], &["--dry-run"][..]] {
        for code in [0, 1, 2, 3, 4, 7, 255] {
            let script = format!("exit {code}");
            let out = sandbox(&dir, options, &["/bin/sh", "-c", &script]);
            assert_eq!(out.status.code(), Some(code), "{options:?} {out:?}");
        }
    }
}

#[test]
fn a_timeout_exits_1() {
    let dir = TempDir::new().unwrap();
    let out = sandbox(&dir, &["--timeout", "1"], &["/bin/sleep", "30"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(stderr(&out).contains("TIMEOUT"), "{out:?}");
}

#[test]
fn a_command_that_a_signal_ends_or_that_cannot_start_exits_2() {
    let dir = TempDir::new().unwrap();
    let out = sandbox(&dir, &[], &["/bin/sh", "-c", "kill -9 $$"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(
        stderr(&out).contains("child terminated by signal"),
        "{out:?}"
    );

    let out = sandbox(&dir, &[], &["./no-such-program"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(stderr(&out).contains("failed to spawn child"), "{out:?}");
}

/// Needs a kernel with Landlock network rules. A host without them fails here and is not skipped.
#[cfg(target_os = "linux")]
#[test]
fn a_network_policy_that_landlock_cannot_enforce_exits_4_and_runs_nothing() {
    let run = |net: &str, options: &[&str]| {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("policy.yaml"), format!("net: {net}\n")).unwrap();
        let options = [&["--policy", "policy.yaml"], options].concat();
        let out = sandbox(&dir, &options, &["/bin/echo", "COMMAND_RAN"]);
        let ran = String::from_utf8_lossy(&out.stdout).contains("COMMAND_RAN");
        (out.status.code(), ran, stderr(&out))
    };
    let enforce_net = ["--enforce", "--enforce-net"];

    // The forms that `docs/reference/sandbox-policies.md` lists as rejected.
    for net in [
        r#"{"allow": ["example.com:443"]}"#,
        r#"{"allow": ["192.0.2.1"]}"#,
        r#"{"allow": ["192.0.2.0/24"]}"#,
        r#"{"allow": ["*"]}"#,
        r#"{"allow": ["udp:53"]}"#,
        r#"{"allow": ["443-445"]}"#,
        r#"{"allow": ["0"]}"#,
        r#"{"allow": ["443"], "deny": ["80"]}"#,
    ] {
        let (code, ran, err) = run(net, &enforce_net);
        assert_eq!((code, ran), (Some(4), false), "{net}: {err}");
        assert!(
            err.contains("network policy is not Landlock-net enforceable"),
            "{net}: {err}"
        );

        // Without `--enforce-net` the same policy is not used for the network, so the command runs.
        let (code, ran, err) = run(net, &["--enforce"]);
        assert_eq!((code, ran), (Some(0), true), "{net}: {err}");
    }

    // The form that can be enforced: the refusals above are about the policy, not about the host.
    let (code, ran, err) = run(r#"{"allow": ["443", "tcp:8443"]}"#, &enforce_net);
    assert_eq!((code, ran), (Some(0), true), "{err}");
}
