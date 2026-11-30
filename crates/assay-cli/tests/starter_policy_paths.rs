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

/// The YAML block under the MCP quickstart's "Step 2: Write a Policy" heading.
///
/// Readers copy that block, not the shipped example above, so the guide's own policy is held to
/// the same table. The section is read as Markdown (headings and fences, with a `## ` line inside a
/// fence left alone) and must hold exactly one `yaml` block: with two, the test would judge
/// whichever came first and the other would go unread.
fn quickstart_guide_policy() -> String {
    const GUIDE: &str = include_str!("../../../docs/mcp/quickstart.md");
    const HEADING: &str = "## Step 2: Write a Policy";
    let mut lines = GUIDE.lines();
    assert!(
        lines.any(|line| line.trim_end() == HEADING),
        "docs/mcp/quickstart.md has no {HEADING:?} heading"
    );
    let mut blocks: Vec<(String, Vec<&str>)> = Vec::new();
    let mut open: Option<(String, Vec<&str>)> = None;
    for line in lines {
        match open.take() {
            Some((info, body)) if line.trim_end() == "```" => blocks.push((info, body)),
            Some((info, mut body)) => {
                body.push(line);
                open = Some((info, body));
            }
            None if line.starts_with("## ") => break,
            None => {
                if let Some(info) = line.strip_prefix("```") {
                    open = Some((info.trim().to_string(), Vec::new()));
                }
            }
        }
    }
    assert!(open.is_none(), "{HEADING:?} ends inside an open fence");
    let mut yaml: Vec<String> = blocks
        .into_iter()
        .filter(|(info, _)| info == "yaml")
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
