//! A server's arguments can hold a token. `assay mcp wrap` passes them to the server, and leaves them
//! out of what it prints and out of the files it writes.
use assert_cmd::Command;
use std::{fs, path::Path, time::Duration};
use tempfile::TempDir;

const SECRET: &str = "only-for-the-server";
/// Answers every request with its first argument reversed, which shows that the argument arrived.
const SERVER: &str = "import sys,json\nfor line in sys.stdin:\n r=json.loads(line); print(json.dumps({'jsonrpc':'2.0','id':r['id'],'result':{'reversed':sys.argv[1][::-1]}}),flush=True)\n";
const REQUESTS: &str = concat!(
    r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"allowed","arguments":{}}}"#,
    "\n",
    r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"blocked","arguments":{}}}"#,
    "\n",
);
/// Every file `wrap` can write.
const OUTPUTS: [&str; 8] = [
    "--audit-log",
    "--decision-log",
    "--session-context-out",
    "--session-stop-out",
    "--request-receipts-out",
    "--coverage-out",
    "--state-window-out",
    "--tool-decision-truth-out",
];

fn wrap(dir: &Path) -> Command {
    let policy = "version: '2.0'\nname: server-args\ntools:\n  allow: [allowed]\n";
    fs::write(dir.join("policy.yaml"), policy).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_assay"));
    cmd.current_dir(dir)
        .timeout(Duration::from_secs(15))
        .args(["mcp", "wrap", "--policy", "policy.yaml", "--verbose"])
        .args(["--event-source", "assay://server-args"]);
    cmd
}

#[test]
fn server_arguments_reach_only_the_server() {
    let dir = TempDir::new().unwrap();
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    let python = if cfg!(windows) { "python" } else { "python3" };

    let mut cmd = wrap(dir.path());
    for flag in OUTPUTS {
        cmd.arg(flag).arg(
            out.join(flag.trim_start_matches('-'))
                .with_extension("json"),
        );
    }
    let result = cmd
        .env("ASSAY_TDT_HMAC_KEY", "00".repeat(32))
        .env("ASSAY_TDT_HMAC_KEY_ID", "test-key")
        .args(["--decision-log-new", "--", python, "-c", SERVER, SECRET])
        .write_stdin(REQUESTS)
        .assert()
        .success();
    let stdout = String::from_utf8_lossy(&result.get_output().stdout);
    let stderr = String::from_utf8_lossy(&result.get_output().stderr);

    let reversed: String = SECRET.chars().rev().collect();
    assert!(stdout.contains(&reversed), "the server got no argument");
    assert!(!stdout.contains(SECRET), "stdout: {stdout}");
    assert!(!stderr.contains(SECRET), "stderr: {stderr}");
    assert!(!stderr.contains("import sys"), "stderr: {stderr}");
    let line = format!("[assay] wrapping command: {python} (arguments not shown)\n");
    assert!(stderr.contains(&line), "stderr: {stderr}");

    let files: Vec<_> = fs::read_dir(&out).unwrap().map(|f| f.unwrap()).collect();
    assert_eq!(files.len(), OUTPUTS.len(), "every output was written");
    for file in files {
        let text = fs::read_to_string(file.path()).unwrap();
        assert!(!text.is_empty(), "{:?} is empty", file.file_name());
        assert!(!text.contains(SECRET), "{:?}: {text}", file.file_name());
    }
}

#[test]
fn a_server_that_does_not_start_is_named_without_its_arguments() {
    let dir = TempDir::new().unwrap();
    for (server_args, shown) in [(&[SECRET][..], " (arguments not shown)"), (&[], "")] {
        let result = wrap(dir.path())
            .args(["--", "./no-such-server"])
            .args(server_args)
            .assert()
            .failure();
        let stderr = String::from_utf8_lossy(&result.get_output().stderr);
        let line = format!("[assay] wrapping command: ./no-such-server{shown}\n");
        assert!(stderr.contains(&line), "stderr: {stderr}");
        assert!(!stderr.contains(SECRET), "stderr: {stderr}");
    }
}
