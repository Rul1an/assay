//! A command's arguments can hold a token. `assay mcp discover`, the banner of `assay sandbox` and the
//! report and bundle that it writes name the program and say that the arguments are not shown.
#[cfg(unix)]
use assay_evidence::bundle::BundleReader;
use assert_cmd::Command;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::{fs, path::Path, process::Stdio};
use tempfile::TempDir;

const SECRET: &str = "only-for-the-command";
const NOT_SHOWN: &str = "(arguments not shown)";

fn assay() -> Command {
    Command::new(env!("CARGO_BIN_EXE_assay"))
}

fn reversed(text: &str) -> String {
    text.chars().rev().collect()
}

/// What one `discover` run wrote. `label` is safe to print: a process scan also sees other programs
/// on this machine, so a failing test must not print `text`.
struct Document {
    label: String,
    text: String,
    servers: Vec<Value>,
}

impl Document {
    fn server(&self, key: &str, value: &str) -> &Value {
        self.servers
            .iter()
            .find(|server| server[key] == value)
            .unwrap_or_else(|| panic!("{}: no server with {key} {value}", self.label))
    }
}

/// Runs one scan method and returns the JSON and the YAML, each from stdout and from `--output`.
fn discover(home: &Path, method: &str) -> Vec<Document> {
    let policy = home.join("policy.yaml");
    let body = format!("version: '2.0'\nname: discover\ntools:\n  allow: [read]\ndiscovery:\n  enabled: true\n  methods: [{method}]\n");
    fs::write(&policy, body).unwrap();
    let mut documents = Vec::new();
    for format in ["json", "yaml"] {
        let file = home.join(format!("inventory.{format}"));
        for output in [None, Some(&file)] {
            let label = format!("{format}, to a file: {}", output.is_some());
            let mut cmd = assay();
            cmd.env("HOME", home)
                .env("APPDATA", home)
                .args(["mcp", "discover", "--format", format, "--policy"])
                .arg(&policy);
            if let Some(path) = output {
                cmd.arg("--output").arg(path);
            }
            let run = cmd.output().unwrap();
            assert!(run.status.success(), "{label}: {:?}", run.status);
            assert!(
                !String::from_utf8_lossy(&run.stderr).contains(SECRET),
                "{label}: stderr shows an argument"
            );
            let stdout = String::from_utf8(run.stdout).unwrap();
            let text = match output {
                Some(path) => {
                    assert!(stdout.is_empty(), "{label}: stdout is not empty");
                    fs::read_to_string(path).unwrap()
                }
                None => stdout,
            };
            let document: Value = if format == "json" {
                serde_json::from_str(&text).unwrap()
            } else {
                serde_yaml::from_str(&text).unwrap()
            };
            let servers = document["servers"].as_array().unwrap().clone();
            documents.push(Document {
                label,
                text,
                servers,
            });
        }
        // `mcp kill` reads this file with a closed reader. The target matches no server, so nothing
        // is stopped, and the message shows that the file was read.
        let kill = assay()
            .args(["mcp", "kill", "no-such-server", "--inventory"])
            .arg(&file)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&kill.stderr);
        assert!(
            stderr.contains("Could not resolve target 'no-such-server'"),
            "{format}: mcp kill did not read the inventory"
        );
    }
    documents
}

#[test]
fn discover_shows_a_configured_server_without_its_arguments() {
    let home = TempDir::new().unwrap();
    let token = format!("--token={SECRET}");
    // (name, command, args, shown command, shown args)
    let cases = [
        (
            "with-arguments",
            "node".to_owned(),
            json!(["server.js", token]),
            "node".to_owned(),
            json!([NOT_SHOWN]),
        ),
        (
            "without-arguments",
            "node".to_owned(),
            json!([]),
            "node".to_owned(),
            json!([]),
        ),
        (
            "space-after-the-program",
            "node ".to_owned(),
            json!([]),
            "node".to_owned(),
            json!([]),
        ),
        (
            "whole-line-in-command",
            format!("npx -y server {token}"),
            json!([]),
            format!("npx {NOT_SHOWN}"),
            json!([]),
        ),
        (
            "assignment-in-command",
            format!("API_TOKEN={SECRET} npx server"),
            json!([]),
            NOT_SHOWN.to_owned(),
            json!([]),
        ),
        (
            "control-characters-in-command",
            "no\x1b[31mde".to_owned(),
            json!([]),
            r#""no\u{1b}[31mde""#.to_owned(),
            json!([]),
        ),
        (
            "only-control-characters-in-command",
            "\x1b[31m".to_owned(),
            json!([]),
            r#""\u{1b}[31m""#.to_owned(),
            json!([]),
        ),
        (
            "backslashes-in-command",
            r"C:\tools\server.exe".to_owned(),
            json!([]),
            r"C:\tools\server.exe".to_owned(),
            json!([]),
        ),
        (
            "quotes-and-letters-in-command",
            r#"d'été-"日本""#.to_owned(),
            json!([]),
            r#"d'été-"日本""#.to_owned(),
            json!([]),
        ),
        // A space does not say whether a path or an argument follows, so the rest is left out.
        (
            "path-with-a-space",
            "/opt/My Tools/server".to_owned(),
            json!([]),
            format!("/opt/My {NOT_SHOWN}"),
            json!([]),
        ),
    ];
    let servers: serde_json::Map<String, Value> = cases
        .iter()
        .map(|(name, command, args, _, _)| {
            let server = json!({"command": command, "args": args, "env": {"API_TOKEN": SECRET}});
            ((*name).to_owned(), server)
        })
        .collect();
    let config = json!({ "mcpServers": servers }).to_string();
    // The path on Unix, and the one on Windows, where `APPDATA` names the directory.
    for dir in [".config/claude", "Claude"] {
        fs::create_dir_all(home.path().join(dir)).unwrap();
    }
    let config_path = if cfg!(windows) {
        "Claude/claude_desktop_config.json"
    } else {
        ".config/claude/claude_desktop_config.json"
    };
    fs::write(home.path().join(config_path), config).unwrap();

    for document in discover(home.path(), "config_files") {
        let label = &document.label;
        for (name, _, _, command, args) in &cases {
            let server = document.server("name", name);
            assert_eq!(
                server["transport"],
                json!({"type": "stdio", "command": command, "args": args}),
                "{label}: {name}"
            );
            assert_eq!(server["env_vars"], json!(["API_TOKEN"]), "{label}: {name}");
        }
        assert!(!document.text.contains(SECRET), "{label}");
    }
}

#[test]
fn discover_shows_a_running_server_without_its_arguments() {
    // Prints its pid and its last argument reversed, then waits until this test closes its stdin.
    const SERVER: &str =
        "import os,sys\nprint(os.getpid(), sys.argv[-1][::-1], flush=True)\nsys.stdin.read()\n";
    let home = TempDir::new().unwrap();
    let python = if cfg!(windows) { "python" } else { "python3" };
    let mut server = std::process::Command::new(python)
        .args(["-c", SERVER, "mcp-server", SECRET])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = String::new();
    BufReader::new(server.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    let (pid, argument) = ready.trim().split_once(' ').unwrap();
    assert_eq!(argument, reversed(SECRET), "the server got no argument");

    for document in discover(home.path(), "processes") {
        let label = &document.label;
        let source = &document.server("id", &format!("proc-{pid}"))["source"];
        assert_eq!(source["type"], "running_process", "{label}");
        assert_eq!(source["pid"].to_string(), pid, "{label}");
        let cmdline = source["cmdline"].as_str().unwrap();
        let program = cmdline
            .strip_suffix(&format!(" {NOT_SHOWN}"))
            .unwrap_or_else(|| panic!("{label}: {cmdline}"));
        assert!(
            program.to_lowercase().contains("python") && !program.contains(' '),
            "{label}: {program}"
        );
        assert!(!document.text.contains(SECRET), "{label}");
    }
    drop(server.stdin.take());
    assert!(server.wait().unwrap().success());
}

#[cfg(unix)]
#[test]
fn the_sandbox_banner_shows_the_command_without_its_arguments() {
    for (command, stdout, shown) in [
        (
            &["echo", SECRET][..],
            format!("{SECRET}\n"),
            format!("Command: echo {NOT_SHOWN}\n"),
        ),
        (&["echo"][..], "\n".to_owned(), "Command: echo\n".to_owned()),
    ] {
        let run = assay()
            .args(["sandbox", "--"])
            .args(command)
            .output()
            .unwrap();
        assert!(run.status.success(), "{:?}", run.status);
        // The command prints its argument, which shows that the argument arrived.
        assert_eq!(String::from_utf8_lossy(&run.stdout), stdout);
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(stderr.contains(&shown), "stderr: {stderr}");
        assert!(!stderr.contains(SECRET), "stderr: {stderr}");
    }
}

#[cfg(unix)]
#[test]
fn the_sandbox_report_shows_the_command_without_its_arguments() {
    for (command, stdout, shown) in [
        (
            &["echo", SECRET][..],
            format!("{SECRET}\n"),
            format!("- **Command**: echo {NOT_SHOWN}\n"),
        ),
        (
            &["echo"][..],
            "\n".to_owned(),
            "- **Command**: echo\n".to_owned(),
        ),
    ] {
        let dir = TempDir::new().unwrap();
        let run = assay()
            .args(["sandbox", "--profile"])
            .arg(dir.path().join("p.yaml"))
            .arg("--")
            .args(command)
            .output()
            .unwrap();
        assert!(run.status.success(), "{:?}", run.status);
        // The command prints its argument, which shows that the argument arrived.
        assert_eq!(String::from_utf8_lossy(&run.stdout), stdout);
        let report = fs::read_to_string(dir.path().join("p.yaml.report.md")).unwrap();
        assert!(report.contains(&shown), "report: {report}");
        // `--profile` writes the suggestion, the evidence profile and the report.
        let files: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(files.len(), 3, "{files:?}");
        for file in files {
            let path = file.unwrap().path();
            let text = fs::read_to_string(&path).unwrap();
            assert!(!text.contains(SECRET), "{}: {text}", path.display());
        }
    }
}

/// The `args_digest` that `assay mcp inventory` gives for a server with these arguments.
#[cfg(unix)]
fn inventory_args_digest(args: &[&str]) -> Value {
    let home = TempDir::new().unwrap();
    let dir = home.path().join(".config/claude");
    fs::create_dir_all(&dir).unwrap();
    let config = json!({"mcpServers": {"same-arguments": {"command": "echo", "args": args}}});
    fs::write(dir.join("claude_desktop_config.json"), config.to_string()).unwrap();
    let run = assay()
        .env("HOME", home.path())
        .args(["mcp", "inventory"])
        .output()
        .unwrap();
    assert!(run.status.success(), "{:?}", run.status);
    let document: Value = serde_json::from_slice(&run.stdout).unwrap();
    let rows = document["servers"].as_array().unwrap();
    let row = rows
        .iter()
        .find(|row| row["server_id"] == "claude_desktop-same-arguments");
    row.expect("the configured server")["args_digest"].clone()
}

#[cfg(unix)]
#[test]
fn the_sandbox_bundle_holds_a_digest_instead_of_the_arguments() {
    let dir = TempDir::new().unwrap();
    let mut run_roots = std::collections::BTreeSet::new();
    let cases = [
        (&[SECRET][..], json!(["echo", NOT_SHOWN])),
        (&["other"][..], json!(["echo", NOT_SHOWN])),
        // One argument with a space is not two arguments.
        (&["a b"][..], json!(["echo", NOT_SHOWN])),
        (&["a", "b"][..], json!(["echo", NOT_SHOWN])),
        (&[][..], json!(["echo"])),
    ];
    for (index, (args, command)) in cases.iter().enumerate() {
        let bundle = dir.path().join(format!("{index}.tar.gz"));
        let run = assay()
            .args(["sandbox", "--profile"])
            .arg(dir.path().join("p.yaml"))
            .arg("--bundle")
            .arg(&bundle)
            .args(["--", "echo"])
            .args(*args)
            .output()
            .unwrap();
        assert!(run.status.success(), "{:?}", run.status);
        // The command prints its arguments, which shows that they arrived.
        let stdout = String::from_utf8(run.stdout).unwrap();
        assert_eq!(stdout, format!("{}\n", args.join(" ")));

        let reader = BundleReader::open(fs::File::open(&bundle).unwrap()).unwrap();
        let events = reader.events_vec().unwrap();
        // The manifest and every event, not only the summary.
        let text = format!(
            "{} {}",
            serde_json::to_string(reader.manifest()).unwrap(),
            serde_json::to_string(&events).unwrap()
        );
        assert!(!text.contains(SECRET), "{text}");
        let summary = events
            .iter()
            .find(|event| event.type_ == "assay.sandbox.summary")
            .unwrap();
        assert_eq!(&summary.payload["command"], command, "{args:?}");
        let digest = &summary.payload["args_digest"];
        assert_eq!(digest, &inventory_args_digest(args), "{args:?}");
        assert!(digest.as_str().unwrap().starts_with("sha256:"), "{digest}");
        run_roots.insert(reader.run_root().to_owned());
    }
    // `run_root` is the bundle id and the store key. Runs with other arguments must not share it.
    assert_eq!(run_roots.len(), cases.len(), "{run_roots:?}");
}

/// A command line in quotes is one word for the shell, so all of it arrives as the program.
#[test]
fn a_command_line_given_as_the_program_is_cut_after_its_first_word() {
    let dir = TempDir::new().unwrap();
    let policy = "version: '2.0'\nname: one-word\ntools:\n  allow: [read]\n";
    fs::write(dir.path().join("policy.yaml"), policy).unwrap();
    let wrap = &["mcp", "wrap", "--policy", "policy.yaml", "--"][..];
    for (command, line) in [
        (&["sandbox", "--"][..], "Command: "),
        (wrap, "[assay] wrapping command: "),
    ] {
        for (program, shown) in [
            (
                format!("./no-such-program --token={SECRET}"),
                format!("./no-such-program {NOT_SHOWN}"),
            ),
            (format!("API_TOKEN={SECRET}"), NOT_SHOWN.to_owned()),
            (format!(" {SECRET}"), NOT_SHOWN.to_owned()),
            // The first word ends at the line break, before control characters are escaped.
            (
                format!("./no-such-program\n{SECRET}"),
                format!("./no-such-program {NOT_SHOWN}"),
            ),
            // What controls a terminal or cannot be seen is escaped, not removed: without it the name
            // of another program could be left.
            (
                "./no\x1b[31m-such\x1b]0;title\x07\u{9b}-program".to_owned(),
                r#""./no\u{1b}[31m-such\u{1b}]0;title\u{7}\u{9b}-program""#.to_owned(),
            ),
            (
                "./no-such\u{202e}-program".to_owned(),
                r#""./no-such\u{202e}-program""#.to_owned(),
            ),
            (
                "./no-such\u{200b}-program\u{fe0f}".to_owned(),
                r#""./no-such\u{200b}-program\u{fe0f}""#.to_owned(),
            ),
            (
                format!("\x1b[31m {SECRET}"),
                format!(r#""\u{{1b}}[31m" {NOT_SHOWN}"#),
            ),
        ] {
            let run = assay()
                .current_dir(dir.path())
                .args(command)
                .arg(&program)
                .output()
                .unwrap();
            assert!(!run.status.success(), "{program:?} started");
            let stderr = String::from_utf8_lossy(&run.stderr);
            assert!(
                stderr.contains(&format!("{line}{shown}\n")),
                "stderr: {stderr}"
            );
            assert!(!stderr.contains(SECRET), "stderr: {stderr}");
        }
    }
}
