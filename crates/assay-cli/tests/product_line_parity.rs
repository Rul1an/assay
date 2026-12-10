//! One sentence says what Assay does, and a user meets it in three places
//! before running anything: the README headline, the crate description on
//! crates.io, and the first line of `assay --help`. These tests keep the three
//! equal, so a change to one cannot leave the others behind.

use assert_cmd::Command;

const README: &str = include_str!("../../../README.md");

/// The README headline is the first `<strong>` element of the page.
fn readme_headline() -> &'static str {
    let open = "<strong>";
    let start = README.find(open).expect("README has a <strong> headline") + open.len();
    let end = start
        + README[start..]
            .find("</strong>")
            .expect("README headline is closed");
    README[start..end].trim()
}

/// The README ends its headline with a period; the other two surfaces may not.
fn without_final_period(text: &str) -> &str {
    let text = text.trim();
    text.strip_suffix('.').unwrap_or(text)
}

#[test]
fn crate_description_is_the_readme_headline() {
    assert_eq!(
        without_final_period(env!("CARGO_PKG_DESCRIPTION")),
        without_final_period(readme_headline()),
        "crates/assay-cli/Cargo.toml `description` must equal the README headline"
    );
}

#[test]
fn help_summary_is_the_readme_headline() {
    let output = Command::cargo_bin("assay")
        .expect("assay binary")
        .arg("--help")
        .output()
        .expect("run assay --help");
    assert!(output.status.success(), "assay --help exits 0");
    let stdout = String::from_utf8(output.stdout).expect("help is UTF-8");
    let summary = stdout.lines().next().expect("help prints a summary line");
    assert_eq!(
        without_final_period(summary),
        without_final_period(readme_headline()),
        "the `about` line in crates/assay-cli/src/cli/args/mod.rs must equal the README headline"
    );
}
