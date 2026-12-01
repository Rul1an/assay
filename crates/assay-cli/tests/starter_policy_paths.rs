use assay_core::mcp::policy::{McpPolicy, PolicyDecision, PolicyState};
use serde_json::json;
use std::path::Path;

fn allows(policy: &McpPolicy, tool: &str, argument: &str) -> bool {
    let args = json!({ "path": argument });
    match policy.evaluate(tool, &args, &mut PolicyState::default(), None) {
        PolicyDecision::Allow => true,
        PolicyDecision::Deny { code, .. } if code == "E_ARG_SCHEMA" => false,
        other => panic!("unexpected decision for {tool} {argument:?}: {other:?}"),
    }
}

fn check_paths(file: &str, tool: &str, root: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
    let policy = McpPolicy::from_file(&path).unwrap();
    check_policy_paths(&policy, file, tool, root);
}

fn check_policy_paths(policy: &McpPolicy, label: &str, tool: &str, root: &str) {
    for (suffix, expected) in [
        ("/notes/.draft v1.txt", true),
        ("/notes/..archive", true),
        ("/notes/../draft", false),
        ("/..", false),
        ("/./draft", false),
        ("/notes//draft", false),
        ("-other/draft", false),
        ("/notes\\draft", false),
        ("/draft\n", false),
    ] {
        let argument = format!("{root}{suffix}");
        assert_eq!(
            allows(policy, tool, &argument),
            expected,
            "{label} {tool} {argument:?}"
        );
    }
}

#[test]
fn preset_paths() {
    for preset in ["default", "dev", "hardened"] {
        let file = format!("packs/{preset}-policy.yaml");
        for root in ["/app", "/data"] {
            check_paths(&file, "read_file", root);
            if preset == "hardened" {
                check_paths(&file, "list_directory", root);
                check_paths(&file, "search_files", root);
            }
        }
        if preset != "hardened" {
            check_paths(&file, "read_file", "/workspace");
        }
    }
}

#[test]
fn quickstart_paths() {
    for tool in ["read_file", "list_dir"] {
        check_paths(
            "../../examples/mcp-quickstart/policy.yaml",
            tool,
            "/tmp/assay-demo",
        );
    }
}

/// A fenced code block's opening line: three or more backticks or tildes after any indentation.
/// Returns the fence character, its length and the first word of the info string, lowercased.
fn fence_open(line: &str) -> Option<(char, usize, String)> {
    let rest = line.trim_start();
    let fence = rest.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let len = rest.chars().take_while(|c| *c == fence).count();
    if len < 3 {
        return None;
    }
    // The fence characters are ASCII, so `len` is also a byte offset.
    let info = rest[len..].split_whitespace().next().unwrap_or("");
    Some((fence, len, info.to_lowercase()))
}

/// A line that closes a block opened with `len` of `fence`: only that character, at least as many.
fn fence_closes(line: &str, fence: char, len: usize) -> bool {
    let line = line.trim();
    line.chars().count() >= len && line.chars().all(|c| c == fence)
}

/// The YAML block under the MCP quickstart's "Step 2: Write a Policy" heading.
///
/// Readers copy that block, not the shipped example above, so the guide's own policy is held to
/// the same table. The section is read as Markdown: headings, and fenced blocks opened by
/// backticks or tildes at any indentation, with a `## ` line inside a fence left alone. Every
/// fence must name a language, and exactly one may be `yaml` or `yml`: with two, the test would
/// judge one and the other would go unread, and a fence without a language could hold a policy
/// nobody checks. An indented code block without a fence is not read.
fn quickstart_guide_policy() -> String {
    const GUIDE: &str = include_str!("../../../docs/mcp/quickstart.md");
    const HEADING: &str = "## Step 2: Write a Policy";
    let mut lines = GUIDE.lines();
    assert!(
        lines.any(|line| line.trim_end() == HEADING),
        "docs/mcp/quickstart.md has no {HEADING:?} heading"
    );
    let mut blocks: Vec<(String, Vec<&str>)> = Vec::new();
    let mut open: Option<(char, usize, String, Vec<&str>)> = None;
    for line in lines {
        match open.take() {
            Some((fence, len, info, body)) if fence_closes(line, fence, len) => {
                blocks.push((info, body))
            }
            Some((fence, len, info, mut body)) => {
                body.push(line);
                open = Some((fence, len, info, body));
            }
            None if line.starts_with("## ") => break,
            None => {
                if let Some((fence, len, info)) = fence_open(line) {
                    open = Some((fence, len, info, Vec::new()));
                }
            }
        }
    }
    assert!(open.is_none(), "{HEADING:?} ends inside an open fence");
    assert!(
        blocks.iter().all(|(info, _)| !info.is_empty()),
        "{HEADING:?} has a code fence with no language; a policy in it would go unread"
    );
    let mut yaml: Vec<String> = blocks
        .into_iter()
        .filter(|(info, _)| info == "yaml" || info == "yml")
        .map(|(_, body)| body.join("\n"))
        .collect();
    assert_eq!(
        yaml.len(),
        1,
        "{HEADING:?} must hold exactly one yaml block, found {}",
        yaml.len()
    );
    yaml.remove(0)
}

#[test]
fn quickstart_guide_paths() {
    let block = quickstart_guide_policy();
    // Loaded the way `assay mcp wrap --policy` loads a file, including its refusal of keys no
    // reader acts on: a guide policy wrap would refuse is not one a reader can run.
    let (policy, source) = McpPolicy::from_slice_with_source(block.as_bytes())
        .expect("the guide's Step 2 policy must load");
    let (refused, _notes) = source.wrap_diagnostics();
    assert!(
        refused.is_empty(),
        "assay mcp wrap refuses the guide's Step 2 policy: {refused:?}"
    );
    // Every tool the policy allows is held to the table, not a list kept here: an allowed tool
    // with no schema takes any path, and a hand-kept list is how that tool would go unread.
    let allowed = policy.tools.allow.clone().unwrap_or_default();
    assert!(
        !allowed.is_empty(),
        "the guide's Step 2 policy allows no tool"
    );
    for tool in &allowed {
        check_policy_paths(&policy, "docs/mcp/quickstart.md Step 2", tool, "/app");
    }
}

#[test]
fn fixed_demo_paths() {
    let file = "../../examples/demo/filesystem-mcp-hardened-fixed.yaml";
    for root in [
        "/workspace",
        "/home/example/projects",
        "/Users/example/Developer",
    ] {
        for tool in ["read_file", "list_directory"] {
            check_paths(file, tool, root);
        }
    }
}

#[test]
fn fixed_demo_directory_roots_and_temporary_reads() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/demo/filesystem-mcp-hardened-fixed.yaml");
    let policy = McpPolicy::from_file(&path).unwrap();
    for (tool, argument, expected) in [
        ("list_directory", "/workspace", true),
        ("list_directory", "/home/../projects", false),
        ("read_file", "/tmp/assay-example/note", true),
        ("read_file", "/tmp/assay-example/../note", false),
        ("read_file", "/tmp/other/note", false),
        ("list_directory", "/tmp/assay-example", false),
    ] {
        assert_eq!(
            allows(&policy, tool, argument),
            expected,
            "{tool} {argument}"
        );
    }
}
