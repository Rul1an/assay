//! The text report of `assay evidence lint` prints a command under every finding: "run this to have
//! the rule explained". In 9.1.0 most of those commands failed. `--explain` did not know the rules
//! that are built into the engine, and the hint left out the pack a rule came from, so every pack
//! but the default one ended in "not found in selected packs".
//!
//! So the property is stated on the command, not on its wording: take each hint as it is printed,
//! give it to a shell, and it exits 0 and explains the rule of its own finding. A pack chooses its
//! rule ids and a user chooses the path of a pack, so the hint also has to survive a shell when
//! those hold a space, a quote or a command.

use assay_evidence::lint::packs::BUILTIN_PACKS;
use assay_evidence::lint::rules::RULES;
use assay_evidence::{BundleWriter, EvidenceEvent};
use serde_json::json;
use std::fs::File;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::{tempdir, TempDir};

const ASSAY: &str = env!("CARGO_BIN_EXE_assay");
const BUNDLE: &str = "bundle.tar.gz";

/// One event that breaks two built-in rules (a secret in the subject, a source that is no URN) and
/// satisfies hardly any pack rule.
fn workspace() -> TempDir {
    let dir = tempdir().expect("tempdir");
    let mut writer =
        BundleWriter::new(File::create(dir.path().join(BUNDLE)).expect("create bundle"));
    let mut event = EvidenceEvent::new("assay.test.lint", "x:lint", "run", 0, json!({}));
    event.subject = Some("token=abc123".into());
    writer.add_event(event);
    writer.finish().expect("finish bundle");
    dir
}

/// A pack with one rule that this bundle breaks.
fn write_pack(dir: &Path, file: &str, rule_id: &str) {
    let pack = json!({
        "name": "own-pack",
        "version": "1.0.0",
        "kind": "security",
        "description": "one rule that fails",
        "author": "test",
        "license": "Apache-2.0",
        "requires": { "assay_min_version": ">=3.3.0" },
        "rules": [{
            "id": rule_id,
            "severity": "warning",
            "description": "the rule of the pack",
            "event_types": ["assay.never.emitted"],
            "check": { "type": "event_count", "min": 1 }
        }]
    });
    // JSON is YAML, and it quotes any rule id. YAML takes a C1 control only as an escape.
    let yaml: String = pack
        .to_string()
        .chars()
        .map(|c| match c {
            '\u{80}'..='\u{ffff}' => format!("\\u{:04x}", c as u32),
            c => c.to_string(),
        })
        .collect();
    std::fs::write(dir.join(file), yaml).expect("write pack");
}

/// Run in `dir`, away from any pack the machine has configured.
fn run(command: &mut Command, dir: &Path) -> Output {
    command
        .current_dir(dir)
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir)
        .env("APPDATA", dir)
        .env_remove("RUST_LOG")
        .output()
        .expect("run the command")
}

fn lint(dir: &Path, args: &[&str]) -> Output {
    run(
        Command::new(ASSAY).args(["evidence", "lint"]).args(args),
        dir,
    )
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// The command under each finding of the report. `None` where the report prints no command.
fn hints(dir: &Path, pack: Option<&str>) -> Vec<Option<String>> {
    let pack = pack.map(|p| format!("--pack={p}"));
    let mut args = vec![BUNDLE, "--fail-on", "none"];
    args.extend(pack.as_deref());
    let out = lint(dir, &args);
    let report = stderr(&out);
    assert_eq!(out.status.code(), Some(0), "lint {pack:?}: {report}");

    let lines: Vec<&str> = report.lines().collect();
    (0..lines.len())
        .filter(|&i| lines[i].starts_with('['))
        .map(|i| {
            let hint = lines.get(i + 1)?.strip_prefix("  Hint: run `")?;
            Some(hint.strip_suffix('`').expect("a closed hint").to_owned())
        })
        .collect()
}

/// The rules the findings name, in the order of the report.
fn finding_rules(dir: &Path, pack: Option<&str>) -> Vec<String> {
    let pack = pack.map(|p| format!("--pack={p}"));
    let mut args = vec![BUNDLE, "--fail-on", "none", "--format", "json"];
    args.extend(pack.as_deref());
    let out = lint(dir, &args);
    assert_eq!(
        out.status.code(),
        Some(0),
        "lint {pack:?}: {}",
        stderr(&out)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("a JSON report");
    report["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .map(|f| f["rule_id"].as_str().expect("rule_id").to_owned())
        .collect()
}

/// Give `hint` to a shell that finds this build as `assay`.
#[cfg(unix)]
fn follow(dir: &Path, hint: &str) -> Output {
    let bin = Path::new(ASSAY).parent().expect("the build directory");
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    run(
        Command::new("/bin/sh").args(["-c", hint]).env("PATH", path),
        dir,
    )
}

/// `cmd` and PowerShell quote in their own ways. The hints that need no quotes are held to the
/// property here as well.
#[cfg(not(unix))]
fn follow(dir: &Path, hint: &str) -> Output {
    let mut words = hint.split_whitespace();
    assert_eq!(words.next(), Some("assay"), "{hint}");
    run(Command::new(ASSAY).args(words), dir)
}

/// Every command that is printed explains the rule of its own finding. Returns the rules, each with
/// whether it has a command, so that a caller can see that the case it is about was there.
fn assert_printed_hints_work(dir: &Path, pack: Option<&str>) -> Vec<(String, bool)> {
    let rules = finding_rules(dir, pack);
    let hints = hints(dir, pack);
    assert_eq!(rules.len(), hints.len(), "{pack:?}");
    for (rule, hint) in rules.iter().zip(&hints) {
        let Some(hint) = hint else { continue };
        let out = follow(dir, hint);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{pack:?}: `{hint}` failed: {}",
            stderr(&out)
        );
        assert_eq!(
            stdout(&out).lines().next(),
            Some(rule.as_str()),
            "{pack:?}: `{hint}` explained another rule"
        );
    }
    let printed = hints.iter().map(Option::is_some);
    rules.into_iter().zip(printed).collect()
}

/// [`assert_printed_hints_work`], and no finding is without a command.
fn assert_hints_work(dir: &Path, pack: Option<&str>) -> Vec<String> {
    assert_printed_hints_work(dir, pack)
        .into_iter()
        .map(|(rule, printed)| {
            assert!(printed, "{pack:?}: no command for {rule}");
            rule
        })
        .collect()
}

#[test]
fn every_hint_works_with_the_default_pack_and_with_every_built_in_pack() {
    let dir = workspace();
    let rules = assert_hints_work(dir.path(), None);
    for built_in in ["ASSAY-W001", "ASSAY-I001"] {
        assert!(rules.iter().any(|r| r == built_in), "{rules:?}");
    }

    let mut packs_with_findings = 0;
    for (name, _) in BUILTIN_PACKS {
        let rules = assert_hints_work(dir.path(), Some(name));
        packs_with_findings += usize::from(rules.iter().any(|r| r.starts_with(name)));
    }
    // Control: without a finding of its own, a pack says nothing about its hints.
    assert!(packs_with_findings >= 4, "{packs_with_findings}");

    let two = "cicd-starter,eu-ai-act-baseline";
    let rules = assert_hints_work(dir.path(), Some(two));
    for pack in two.split(',') {
        assert!(rules.iter().any(|r| r.starts_with(pack)), "{rules:?}");
    }
}

#[test]
fn a_hint_names_the_file_a_pack_was_loaded_from() {
    let dir = workspace();
    write_pack(dir.path(), "own.yaml", "OWN-1");
    let rules = assert_hints_work(dir.path(), Some("./own.yaml"));
    assert!(
        rules.contains(&"own-pack@1.0.0:OWN-1".to_owned()),
        "{rules:?}"
    );
}

/// Two packs can hold the same rule. The engine runs the first one, so the hint explains that one.
#[test]
fn a_hint_explains_the_definition_that_ran() {
    let dir = workspace();
    write_pack(dir.path(), "first.yaml", "OWN-1");
    let first = std::fs::read_to_string(dir.path().join("first.yaml")).expect("read pack");
    let second = first
        .replace("the rule of the pack", "the second definition")
        .replace("\"warning\"", "\"error\"");
    std::fs::write(dir.path().join("second.yaml"), second).expect("write pack");

    let both = Some("first.yaml,second.yaml");
    let rules = finding_rules(dir.path(), both);
    let own: Vec<usize> = (0..rules.len())
        .filter(|&i| rules[i] == "own-pack@1.0.0:OWN-1")
        .collect();
    assert_eq!(own.len(), 1, "one definition runs: {rules:?}");
    // `error` would mean that the second definition ran.
    let report = stderr(&lint(
        dir.path(),
        &[BUNDLE, "--pack", "first.yaml,second.yaml"],
    ));
    assert!(
        report.contains("[warn] own-pack@1.0.0:OWN-1 "),
        "the first definition did not run: {report}"
    );

    let hint = hints(dir.path(), both)[own[0]].clone().expect("a hint");
    let text = stdout(&follow(dir.path(), &hint));
    assert!(
        text.contains("\nthe rule of the pack\n"),
        "`{hint}` explained the other definition: {text}"
    );
}

/// The path is the user's and the rule id is the pack author's. Neither may end a word early or
/// start a command of its own when a user pastes the hint.
#[cfg(unix)]
#[test]
fn a_hint_is_one_command_whatever_the_path_and_the_rule_id_hold() {
    let dir = workspace();
    let id = "A 'b' $(touch pasted) `touch pasted`; touch pasted";
    write_pack(dir.path(), "it's my $HOME pack.yaml", id);
    let rules = assert_hints_work(dir.path(), Some("./it's my $HOME pack.yaml"));
    assert!(rules.contains(&format!("own-pack@1.0.0:{id}")), "{rules:?}");
    assert!(
        !dir.path().join("pasted").exists(),
        "following the hint ran a command from the rule id"
    );
}

/// The report takes out what a terminal must not get, and it does so after the command was made. An
/// escape sequence at the end of a quoted word takes the closing quote with it, and the rest of the
/// line is then read by the shell. So a command that the report would change is not printed at all.
#[cfg(unix)]
#[test]
fn a_command_that_the_report_would_change_is_not_printed() {
    const COMMAND: &str = "; touch pasted; #";
    // The end of a word: a bare ESC, the start of a CSI, OSC and DCS sequence, a whole colour, BEL, a
    // newline, a tab, an 8-bit CSI, a right-to-left override.
    for end in [
        "\x1b", "\x1b[", "\x1b]", "\x1bP", "\x1b[31m", "\x07", "\n", "\t", "\u{9b}", "\u{202e}",
    ] {
        for (file, id) in [
            (format!("own.yaml{end}"), COMMAND.to_owned()),
            ("own.yaml".to_owned(), format!("{COMMAND}{end}")),
            ("own.yaml".to_owned(), format!("OWN-1{end}")),
        ] {
            let dir = workspace();
            write_pack(dir.path(), &file, &id);
            let rules = assert_printed_hints_work(dir.path(), Some(&file));
            let own = (format!("own-pack@1.0.0:{id}"), false);
            assert!(rules.contains(&own), "{file:?}, {id:?}: {rules:?}");
            // The built-in rules of the same report keep their command.
            let built_in = ("ASSAY-W001".to_owned(), true);
            assert!(rules.contains(&built_in), "{file:?}, {id:?}: {rules:?}");
            assert!(
                !dir.path().join("pasted").exists(),
                "{file:?}, {id:?}: following a hint ran a command from the rule id"
            );
        }
    }
}

/// `--pack=-own.yaml` loads this pack. In `--pack -own.yaml` the path would be read as an option.
#[test]
fn a_path_that_reads_as_an_option_gets_no_command() {
    let dir = workspace();
    write_pack(dir.path(), "-own.yaml", "OWN-1");
    let rules = assert_printed_hints_work(dir.path(), Some("-own.yaml"));
    let own = ("own-pack@1.0.0:OWN-1".to_owned(), false);
    assert!(rules.contains(&own), "{rules:?}");
}

/// `cmd` and PowerShell do not agree on what a quote is, so there is no one command to print.
#[cfg(windows)]
#[test]
fn a_command_that_needs_quotes_is_not_printed_on_windows() {
    let dir = workspace();
    for (file, id) in [("own pack.yaml", "OWN-1"), ("own.yaml", "OWN'; calc; '")] {
        write_pack(dir.path(), file, id);
        let rules = assert_printed_hints_work(dir.path(), Some(file));
        let own = (format!("own-pack@1.0.0:{id}"), false);
        assert!(rules.contains(&own), "{rules:?}");
        assert!(
            rules.contains(&("ASSAY-W001".to_owned(), true)),
            "{rules:?}"
        );
    }
}

#[test]
fn every_built_in_rule_is_explained() {
    let dir = tempdir().expect("tempdir");
    for rule in RULES {
        let out = lint(dir.path(), &["--explain", rule.id]);
        assert_eq!(out.status.code(), Some(0), "{}: {}", rule.id, stderr(&out));
        let text = stdout(&out);
        assert_eq!(text.lines().next(), Some(rule.id), "{text}");
        assert!(text.contains(rule.description), "{text}");
        assert!(
            text.contains(&format!("Severity: {:?}\n", rule.default_severity)),
            "{text}"
        );
        let help = rule.help_uri.expect("a built-in rule has a help page");
        assert!(text.lines().any(|l| l.ends_with(help)), "{text}");
    }
}

/// A pack may use the id of a built-in rule. With that pack selected, the short id keeps naming the
/// rule of the pack, as it did before the built-in rules could be explained.
#[test]
fn a_selected_pack_goes_before_a_built_in_rule_with_the_same_id() {
    let dir = workspace();
    write_pack(dir.path(), "own.yaml", "ASSAY-W001");
    let with_pack = lint(
        dir.path(),
        &["--pack", "own.yaml", "--explain", "ASSAY-W001"],
    );
    assert_eq!(with_pack.status.code(), Some(0), "{}", stderr(&with_pack));
    assert!(
        stdout(&with_pack).starts_with("own-pack@1.0.0:ASSAY-W001\n"),
        "{}",
        stdout(&with_pack)
    );

    // The report then holds a finding of each, and each hint still explains its own.
    let rules = assert_hints_work(dir.path(), Some("own.yaml"));
    for id in ["ASSAY-W001", "own-pack@1.0.0:ASSAY-W001"] {
        assert!(rules.iter().any(|r| r == id), "{rules:?}");
    }
}

#[test]
fn an_unknown_rule_exits_1_and_says_where_it_looked() {
    let dir = tempdir().expect("tempdir");
    for id in ["ASSAY-W999", "eu-ai-act-baseline@1.0.0:EU12-002"] {
        let out = lint(dir.path(), &["--explain", id]);
        assert_eq!(out.status.code(), Some(1), "{id}: {}", stdout(&out));
        assert!(out.stdout.is_empty(), "{id}: {}", stdout(&out));
        let text = stderr(&out);
        for part in [id, "cicd-starter", "built-in rules", "--pack"] {
            assert!(text.contains(part), "{id}: no {part:?} in {text}");
        }
    }
}
