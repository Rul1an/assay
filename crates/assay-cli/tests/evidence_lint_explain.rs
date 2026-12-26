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
use serde_json::{json, Value};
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
    write_pack_with(dir, file, rule_id, json!({}));
}

/// [`write_pack`], with `fields` set on the rule.
fn write_pack_with(dir: &Path, file: &str, rule_id: &str, fields: Value) {
    let mut pack = json!({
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
    for (name, value) in fields.as_object().expect("fields") {
        pack["rules"][0][name] = value.clone();
    }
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

/// The shells a user of this platform pastes a hint into.
#[cfg(unix)]
fn shells(line: &str) -> Vec<Command> {
    let mut sh = Command::new("/bin/sh");
    sh.args(["-c", line]);
    vec![sh]
}

#[cfg(windows)]
fn shells(line: &str) -> Vec<Command> {
    let mut cmd = Command::new("cmd");
    cmd.args(["/D", "/C", line]);
    let mut powershell = Command::new("powershell");
    powershell.args(["-NoProfile", "-NonInteractive", "-Command", line]);
    vec![cmd, powershell]
}

/// Give `line` to each shell, with this build as `assay`.
fn follow(dir: &Path, line: &str) -> Vec<Output> {
    let bin = Path::new(ASSAY).parent().expect("the build directory");
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::iter::once(bin.to_owned()).chain(std::env::split_paths(&inherited));
    let path = std::env::join_paths(dirs).expect("PATH");
    shells(line)
        .iter_mut()
        .map(|shell| run(shell.env("PATH", &path), dir))
        .collect()
}

/// Every command that is printed explains the rule of its own finding. Returns the rules, each with
/// whether it has a command, so that a caller can see that the case it is about was there.
fn assert_printed_hints_work(dir: &Path, pack: Option<&str>) -> Vec<(String, bool)> {
    let rules = finding_rules(dir, pack);
    let hints = hints(dir, pack);
    assert_eq!(rules.len(), hints.len(), "{pack:?}");
    for (rule, hint) in rules.iter().zip(&hints) {
        let Some(hint) = hint else { continue };
        for out in follow(dir, hint) {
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

/// Write `first.yaml` and `second.yaml`: one pack name and version, one rule id, two definitions.
fn write_two_definitions(dir: &Path) {
    write_pack(dir, "first.yaml", "OWN-1");
    let first = std::fs::read_to_string(dir.join("first.yaml")).expect("read pack");
    let second = first
        .replace("the rule of the pack", "the second definition")
        .replace("\"warning\"", "\"error\"");
    std::fs::write(dir.join("second.yaml"), second).expect("write pack");
}

/// Two packs can hold the same rule. The engine runs the last one, so the hint explains that one.
#[test]
fn a_hint_explains_the_definition_that_ran() {
    let dir = workspace();
    write_two_definitions(dir.path());
    for (both, severity, description) in [
        ("first.yaml,second.yaml", "error", "the second definition"),
        ("second.yaml,first.yaml", "warn", "the rule of the pack"),
    ] {
        let rules = finding_rules(dir.path(), Some(both));
        let own: Vec<usize> = (0..rules.len())
            .filter(|&i| rules[i] == "own-pack@1.0.0:OWN-1")
            .collect();
        assert_eq!(own.len(), 1, "one definition runs: {rules:?}");
        let report = stderr(&lint(dir.path(), &[BUNDLE, "--pack", both]));
        assert!(
            report.contains(&format!("[{severity}] own-pack@1.0.0:OWN-1 ")),
            "{both}: the last definition did not run: {report}"
        );

        let hint = hints(dir.path(), Some(both))[own[0]]
            .clone()
            .expect("a hint");
        // The same packs with `--explain`, by the full id and by the short one.
        let by_hand = ["own-pack@1.0.0:OWN-1", "OWN-1"]
            .map(|id| lint(dir.path(), &["--pack", both, "--explain", id]));
        for out in follow(dir.path(), &hint).into_iter().chain(by_hand) {
            let text = stdout(&out);
            assert!(
                text.lines().any(|line| line == description),
                "{both}: `{hint}` explained the other definition: {text}{}",
                stderr(&out)
            );
        }
    }
}

/// The pack order decides which definition counts, so lint says when it does. On stderr, because
/// stdout holds the JSON or SARIF document.
#[test]
fn lint_says_that_a_later_pack_replaced_a_rule() {
    let dir = workspace();
    write_two_definitions(dir.path());
    write_pack(dir.path(), "other.yaml", "OWN-2");
    let warnings = |packs: &str, format: &str| -> Vec<String> {
        let args = [
            BUNDLE,
            "--fail-on",
            "none",
            "--format",
            format,
            "--pack",
            packs,
        ];
        let out = lint(dir.path(), &args);
        assert_eq!(out.status.code(), Some(0), "{packs}: {}", stderr(&out));
        if format != "text" {
            serde_json::from_slice::<Value>(&out.stdout).expect("a JSON document");
        }
        let lines = stderr(&out);
        let lines = lines.lines().filter(|line| line.starts_with("Warning: "));
        lines.map(str::to_owned).collect()
    };
    let replaced = |by: &str, from: &str| {
        format!(
            "Warning: {by} replaces 1 rule(s) of {from}. Both are own-pack@1.0.0, and the last \
             pack wins."
        )
    };

    for format in ["text", "json", "sarif"] {
        assert_eq!(
            warnings("first.yaml,second.yaml", format),
            [replaced("second.yaml", "first.yaml")],
            "{format}"
        );
    }
    // A pack that is named twice loses its rule once.
    assert_eq!(
        warnings("first.yaml,./first.yaml,second.yaml", "text"),
        [replaced("second.yaml", "first.yaml")]
    );
    // The last pack is the first one again, so only the pack in between loses its rule.
    assert_eq!(
        warnings("first.yaml,second.yaml,./first.yaml", "text"),
        [replaced("./first.yaml", "second.yaml")]
    );
    // Two files can have one digest: it writes 1 and 1.0 in one way, and leaves out a check that this
    // version does not know. They are still two packs, and the last one is named.
    let equals = |value: Value| json!({ "type": "json_path_exists", "paths": ["/data/n"], "value_equals": value });
    for (file, check) in [
        ("int.yaml", equals(json!(1))),
        ("float.yaml", equals(json!(1.0))),
        ("future-a.yaml", json!({ "type": "future_a" })),
        ("future-b.yaml", json!({ "type": "future_b" })),
    ] {
        write_pack_with(dir.path(), file, "OWN-1", json!({ "check": check }));
    }
    for (one, two) in [
        ("int.yaml", "float.yaml"),
        ("future-a.yaml", "future-b.yaml"),
    ] {
        for (packs, by, from) in [
            (format!("{one},{two}"), two, one),
            (format!("{two},{one}"), one, two),
            (format!("{one},{two},{one}"), one, two),
        ] {
            assert_eq!(warnings(&packs, "text"), [replaced(by, from)], "{packs}");
        }
    }
    for nothing_replaced in [
        "first.yaml",
        "first.yaml,first.yaml",
        "future-a.yaml,./future-a.yaml",
        "first.yaml,other.yaml",
        "cicd-starter,first.yaml",
    ] {
        let none: [&str; 0] = [];
        assert_eq!(
            warnings(nothing_replaced, "text"),
            none,
            "{nothing_replaced}"
        );
    }
}

/// The engine refuses a second definition of a rule in a compliance pack. None of the definitions
/// runs then, so none is explained as the one that counts. The refusal repeats text of the pack.
#[test]
fn explain_refuses_the_packs_that_lint_refuses() {
    let dir = workspace();
    let id = "OWN-1\u{1b}[31m";
    write_pack(dir.path(), "own.yaml", id);
    let own = std::fs::read_to_string(dir.path().join("own.yaml")).expect("read pack");
    let compliance = own.replace(
        "\"kind\":\"security\"",
        "\"kind\":\"compliance\",\"disclaimer\":\"test\"",
    );
    std::fs::write(dir.path().join("compliance.yaml"), compliance).expect("write pack");

    // Control: each pack is explained when it is the only one.
    let canonical = format!("own-pack@1.0.0:{id}");
    for pack in ["own.yaml", "compliance.yaml"] {
        let out = lint(dir.path(), &["--pack", pack, "--explain", id]);
        assert_eq!(out.status.code(), Some(0), "{pack}: {}", stderr(&out));
    }

    for packs in ["own.yaml,compliance.yaml", "compliance.yaml,own.yaml"] {
        let refused = lint(dir.path(), &[BUNDLE, "--pack", packs]);
        assert_eq!(refused.status.code(), Some(2), "{}", stderr(&refused));
        for rule in [id, &canonical] {
            let out = lint(dir.path(), &["--pack", packs, "--explain", rule]);
            assert_eq!(out.status.code(), Some(3), "{packs} {rule}: {out:?}");
            assert_eq!(stdout(&out), "", "{packs} {rule}");
            let refusal = stderr(&out);
            assert!(
                refusal.contains("Rule collision in compliance packs"),
                "{refusal}"
            );
            assert!(!refusal.contains('\u{1b}'), "{refusal:?}");
        }
    }
}

/// A compliance pack refuses a second definition of its rule. The same pack twice holds one, so lint
/// and `--explain` read it as one pack.
#[test]
fn a_compliance_pack_that_is_named_twice_is_one_pack() {
    let dir = workspace();
    let once = "eu-ai-act-baseline";
    let twice = "eu-ai-act-baseline,eu-ai-act-baseline";
    let run = |args: &[&str]| {
        let out = lint(dir.path(), args);
        (out.status.code(), stdout(&out), stderr(&out))
    };

    let report = run(&[BUNDLE, "--pack", once]);
    assert!(
        report.2.contains("Packs: eu-ai-act-baseline@"),
        "{report:?}"
    );
    assert!(report.2.contains("COMPLIANCE DISCLAIMER"), "{report:?}");
    assert_eq!(run(&[BUNDLE, "--pack", twice]), report);

    for rule in ["EU12-001", "NOT-A-RULE"] {
        let explained = run(&["--pack", once, "--explain", rule]);
        assert_eq!(run(&["--pack", twice, "--explain", rule]), explained);
    }
    let known = run(&["--pack", once, "--explain", "EU12-001"]);
    assert_eq!(known.0, Some(0), "{known:?}");
}

/// Two paths can lead to one file. That matters for a pack with a check that this version does not
/// know: only the file tells whether it is the same pack, because the check loads without its content.
#[test]
fn a_file_is_one_pack_whatever_the_path_to_it_is() {
    let dir = workspace();
    let pack = json!({
        "name": "own-pack",
        "version": "1.0.0",
        "kind": "compliance",
        "description": "one rule that this version cannot run",
        "author": "test",
        "license": "Apache-2.0",
        "disclaimer": "not legal advice",
        "requires": { "assay_min_version": ">=3.3.0" },
        "rules": [{
            "id": "OWN-1",
            "severity": "warning",
            "description": "the rule of the pack",
            "check": { "type": "future_check" }
        }]
    });
    let file = dir.path().join("future.yaml");
    std::fs::write(&file, pack.to_string()).expect("write pack"); // JSON is YAML.
    std::fs::copy(&file, dir.path().join("copy.yaml")).expect("copy pack");

    let run = |packs: &str| {
        let out = lint(dir.path(), &[BUNDLE, "--pack", packs]);
        (out.status.code(), stdout(&out), stderr(&out))
    };
    let once = run("future.yaml");
    assert!(once.2.contains("own-pack@1.0.0:OWN-1"), "{once:?}");
    assert_eq!(run("future.yaml,./future.yaml"), once);
    let absolute = file.to_str().expect("a UTF-8 path");
    assert_eq!(run(&format!("future.yaml,{absolute},future.yaml")), once);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&file, dir.path().join("link.yaml")).expect("symlink");
        assert_eq!(run("future.yaml,link.yaml"), once);
    }

    // Control: a copy is another file, and nothing shows that it holds the same check.
    for two in [
        "future.yaml,copy.yaml",
        "future.yaml,./future.yaml,copy.yaml",
    ] {
        let refused = run(two);
        assert_eq!(refused.0, Some(2), "{refused:?}");
        assert!(refused.2.contains("Rule collision"), "{refused:?}");
    }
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

/// `cmd` and PowerShell do not agree on what a quote is, and PowerShell reads a word that starts
/// with `@` as a variable. There is no one command to print then.
#[cfg(windows)]
#[test]
fn a_command_that_a_windows_shell_would_misread_is_not_printed() {
    let dir = workspace();
    for (file, id) in [
        ("own pack.yaml", "OWN-1"),
        ("own.yaml", "OWN'; echo pasted; '"),
        ("@own.yaml", "OWN-1"),
    ] {
        write_pack(dir.path(), file, id);
        let rules = assert_printed_hints_work(dir.path(), Some(file));
        let own = (format!("own-pack@1.0.0:{id}"), false);
        assert!(rules.contains(&own), "{file:?}, {id:?}: {rules:?}");
        let built_in = ("ASSAY-W001".to_owned(), true);
        assert!(rules.contains(&built_in), "{file:?}, {id:?}: {rules:?}");
    }

    // Control: the command that is not printed for `@own.yaml` does fail in PowerShell.
    let line = "assay evidence lint --pack @own.yaml --explain own-pack@1.0.0:OWN-1";
    let powershell = follow(dir.path(), line).pop().expect("PowerShell");
    assert_ne!(powershell.status.code(), Some(0), "{}", stdout(&powershell));
}

/// A built-in rule is explained without its pack, because it has none. `--explain` loads the default
/// pack then, and a file or a directory with the name of that pack goes before the pack itself.
#[test]
fn a_file_named_like_the_default_pack_does_not_get_in_the_way_of_a_built_in_rule() {
    let dir = workspace();
    write_pack(dir.path(), "cicd-starter", "ASSAY-W001");
    let rules = assert_hints_work(dir.path(), None);
    for id in ["ASSAY-W001", "own-pack@1.0.0:ASSAY-W001"] {
        assert!(rules.iter().any(|r| r == id), "{rules:?}");
    }

    // Not a pack at all.
    let dir = workspace();
    std::fs::create_dir(dir.path().join("cicd-starter")).expect("create a directory");
    let rules = assert_hints_work(dir.path(), Some("eu-ai-act-baseline"));
    assert!(rules.iter().any(|r| r == "ASSAY-W001"), "{rules:?}");
}

/// A hint leads from the report to the text of a pack author. That text may not steer the terminal
/// either, and it stays readable.
#[test]
fn the_explanation_of_a_pack_rule_holds_no_terminal_control() {
    // Colour, a clipboard write, a bell, an 8-bit CSI, a right-to-left override.
    const HOSTILE: &str = "\x1b[31mRED\x1b[0m\x1b]52;c;cHduZWQ=\x07\u{9b}31m\u{202e}";
    let dir = workspace();
    let id = format!("OWN-1{HOSTILE}");
    let fields = json!({
        "description": format!("described {HOSTILE}"),
        "article_ref": format!("12(1) {HOSTILE}"),
        "help_markdown": format!("## Fix {HOSTILE}\n\n\tindented\nunterminated \x1b]0;title\nlast line"),
    });
    write_pack_with(dir.path(), "own.yaml", &id, fields);

    let explained = lint(dir.path(), &["--pack", "own.yaml", "--explain", &id]);
    assert_eq!(explained.status.code(), Some(0), "{}", stderr(&explained));
    let own = std::fs::read_to_string(dir.path().join("own.yaml")).expect("read pack");
    let other = own.replace("own-pack", "other-pack");
    std::fs::write(dir.path().join("other.yaml"), other).expect("write pack");
    let ambiguous = lint(
        dir.path(),
        &["--pack", "own.yaml,other.yaml", "--explain", &id],
    );
    assert_eq!(ambiguous.status.code(), Some(1), "{}", stdout(&ambiguous));
    let unknown = lint(dir.path(), &["--explain", &id]);
    assert_eq!(unknown.status.code(), Some(1), "{}", stdout(&unknown));

    let help = stdout(&explained);
    for text in [&help, &stderr(&ambiguous), &stderr(&unknown)] {
        assert!(text.contains("OWN-1RED"), "{text:?}");
        let control = |c: char| (c.is_control() && c != '\n') || c == '\u{202e}';
        assert!(!text.contains(control), "{text:?}");
    }
    for part in ["described RED", "Reference: 12(1) RED", "\n## Fix RED"] {
        assert!(help.contains(part), "no {part:?} in {help:?}");
    }
    // The lines of the help stay lines, and a tab is still an indent.
    assert!(
        help.contains("\n\n    indented\nunterminated \nlast line\n"),
        "{help:?}"
    );
}

#[test]
fn every_built_in_rule_is_explained() {
    let dir = tempdir().expect("tempdir");
    // A pack without a rule of that id does not get in the way.
    let selections: [&[&str]; 2] = [&[], &["--pack", "eu-ai-act-baseline"]];
    for (rule, pack) in RULES.iter().flat_map(|r| selections.map(|p| (r, p))) {
        let out = lint(dir.path(), &[pack, &["--explain", rule.id]].concat());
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
