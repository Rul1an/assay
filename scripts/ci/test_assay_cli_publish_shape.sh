#!/usr/bin/env bash
# Self-test for the compile-time-read rule in scripts/ci/check_assay_cli_publish_shape.sh.
#
# The check is static, so it is tested the way it runs: unmodified, against a tree. Each case
# builds a small workspace in a scratch git repository, copies the check into it, runs it there,
# and compares the exit status and the exact set of findings with what the case declares.
#
# A failing case is the passing base tree plus one change. The finding it expects is then the
# only thing that can have produced the failure, and a finding some other guard raised shows up
# as a line the case did not declare. The base tree carries the negative controls: reads that
# stay inside, prose that only mentions a read, and an excluded file that leaves the package.
#
# The check gets no test seam. No flag or variable points it at another tree; it finds its root
# the way it does in CI, from `git rev-parse --show-toplevel`.
set -euo pipefail

# Each case runs `git init`, and the check asks git where its tree is. Under a git hook both
# would act on the repository the hook runs in, so its state is dropped first.
# shellcheck source=scripts/ci/lib/clear-git-repository-env.sh
# shellcheck disable=SC1091
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib/clear-git-repository-env.sh"

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

python3 - "$ROOT/scripts/ci/check_assay_cli_publish_shape.sh" <<'PY'
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

CHECK = Path(sys.argv[1])
PKG = "crates/assay-cli/"
KNOWN = "scripts/ci/assay_cli_publish_shape_known_escapes.txt"
LEAVES = "which leaves the package"
REFUSED = "path cannot be placed"
NOT_RUST = "which compiles as Rust but is not a .rs file this check reads"
CLIMBS_BACK = "and cargo packages files, not directories"
NOT_FILE_LEVEL = (
    "it is not at file level; inside a block rustc resolves it from the enclosing modules, "
    "which this check does not model"
)


def manifest(exclude):
    entries = "".join(f'    "{entry}",\n' for entry in exclude)
    return (
        "[package]\n"
        'name = "assay-cli"\n'
        'version = "0.0.0"\n'
        "exclude = [\n"
        '    # A comment may quote "tests/not_an_entry.rs" without excluding it.\n'
        f"{entries}"
        "]\n"
        "\n"
        "[dependencies]\n"
        "internal = { workspace = true, optional = true }\n"
    )


def line_of(text, needle):
    """1-based line of the first occurrence of `needle` in `text`."""
    return text.count("\n", 0, text.index(needle)) + 1


EMBEDDED = """\
//! Every read here stays inside the package.
macro_rules! packaged_schema {
    ($name:literal) => {
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/schemas/", $name))
    };
}
pub const REPORT: &str = packaged_schema!("report.json");
pub const NOTES: &str = include_str!("notes.md");
pub const ROOTED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/schemas/report.json"
));
"""

INSIDE = """\
// A `../` that stays inside the package, a path attribute, and prose about reads that would
// leave it: include_str!("../../../README.md") in a comment is not a read.
/* Nor is include_bytes!("../../../README.md") in a block comment /* even a nested one */ . */
fn before_the_attribute() {}
#[path = "support/helper.rs"]
mod helper;
const MAIN: &str = include_str!("../src/main.rs");
const DATA: &[u8] = include_bytes!("fixtures/data.bin");
const SELF: &str = include_str!("./inside.rs");
const QUOTED: &str = "include_str!(\\"../../../README.md\\")";
const RAW: &str = r#"" include_str!("../../../README.md") ""#;
const TICK: char = '"';
const AFTER_TICK: &str = include_str!("../src/notes.md");
"""

WORKSPACE_ONLY = """\
#[path = "../../../tests/support/shared.rs"]
mod shared;
const README: &str = include_str!("../../../README.md");
"""

UNIT_TEST_MODULE = """\
#[cfg(test)]
mod tests {
    const GUIDE: &str = include_str!("../../../docs/guide.md");
}
"""

TEST_ONLY_FILE = """\
//! A whole file that exists only under test.
#![allow(dead_code)]
#![cfg(test)]
const GUIDE: &str = include_str!("../../../docs/guide.md");
"""

PRODUCTION_READ = 'pub const GUIDE: &str = include_str!("../../../docs/guide.md");\n'

BASE = {
    "Cargo.toml": '[workspace]\nmembers = [\n    "crates/assay-cli",\n    "crates/internal",\n]\n',
    "crates/internal/Cargo.toml": '[package]\nname = "internal"\npublish = false\n',
    PKG + "Cargo.toml": manifest(["tests/workspace_only.rs"]),
    PKG + "schemas/report.json": "{}\n",
    PKG + "src/main.rs": "mod embedded;\nfn main() {}\n",
    PKG + "src/embedded.rs": EMBEDDED,
    PKG + "src/notes.md": "notes\n",
    PKG + "tests/inside.rs": INSIDE,
    PKG + "tests/fixtures/data.bin": "data\n",
    PKG + "tests/support/helper.rs": "pub fn help() {}\n",
    PKG + "tests/workspace_only.rs": WORKSPACE_ONLY,
    "README.md": "readme\n",
    "docs/guide.md": "guide\n",
    "tests/support/shared.rs": "pub fn shared() {}\n",
}

# The base tree holds four packaged sources and eight reads: one #[path] and four includes in
# tests/inside.rs, three in src/embedded.rs (one of them through the macro). The four mentions
# in comments and string literals are not reads, and tests/workspace_only.rs is excluded. An
# exact count is what shows the scanner neither went blind nor read prose as code.
CLEAN_SUMMARY = "(4 source file(s), 8 read(s) placed, 1 excluded path(s) honoured)."


def one_file(body, finding, line=1):
    """A case that adds tests/escape.rs and expects one finding, on `line`."""
    return {
        "tree": {PKG + "tests/escape.rs": body},
        "findings": [f"tests/escape.rs:{line}: {finding}"],
    }


def embedded_plus(extra, needle, finding):
    """A case that appends to src/embedded.rs and expects one finding on the line of `needle`."""
    text = EMBEDDED + extra
    return {
        "tree": {PKG + "src/embedded.rs": text},
        "findings": [f"src/embedded.rs:{line_of(text, needle)}: {finding}"],
    }


UNIT_TEST_TEXT = EMBEDDED + UNIT_TEST_MODULE
UNIT_TEST_FINDING = (
    f"src/embedded.rs:{line_of(UNIT_TEST_TEXT, 'const GUIDE')}: "
    f'include_str! reads "../../../docs/guide.md", {LEAVES}'
)
PRODUCTION_TEXT = EMBEDDED + PRODUCTION_READ
PRODUCTION_FINDING = (
    f"src/embedded.rs:{line_of(PRODUCTION_TEXT, 'pub const GUIDE')}: "
    f'include_str! reads "../../../docs/guide.md", {LEAVES}'
)
INNER_CFG_TEXT = EMBEDDED + "mod inner {\n    #![cfg(test)]\n}\n" + PRODUCTION_READ
INNER_CFG_FINDING = (
    f"src/embedded.rs:{line_of(INNER_CFG_TEXT, 'pub const GUIDE')}: "
    f'include_str! reads "../../../docs/guide.md", {LEAVES}'
)
MACRO_TEST_PATH = "<CARGO_MANIFEST_DIR>/../../docs/guide.md"
MACRO_TEST_TEXT = EMBEDDED + (
    "#[cfg(test)]\n"
    "mod tests {\n"
    "    macro_rules! guide {\n"
    "        ($name:literal) => {\n"
    '            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/", $name))\n'
    "        };\n"
    "    }\n"
    '    const GUIDE: &str = guide!("guide.md");\n'
    "}\n"
)
MACRO_TEST_FINDING = (
    f"src/embedded.rs:{line_of(MACRO_TEST_TEXT, 'const GUIDE')}: "
    f'include_str! reads "{MACRO_TEST_PATH}", {LEAVES}'
)

CASES = [
    {"name": "clean", "prints": ["Publish-shape guardrail OK: every file", CLEAN_SUMMARY]},
    # --- an excluded file may leave the package; the same file, no longer excluded, may not.
    {
        "name": "exclude-entry-removed",
        "tree": {PKG + "Cargo.toml": manifest([])},
        "findings": [
            f'tests/workspace_only.rs:1: #[path] reads "../../../tests/support/shared.rs", {LEAVES}',
            f'tests/workspace_only.rs:3: include_str! reads "../../../README.md", {LEAVES}',
        ],
    },
    # --- a read that leaves, in each macro and each spelling.
    {
        "name": "include-str-leaves",
        **one_file(
            'const README: &str = include_str!("../../../README.md");\n',
            f'include_str! reads "../../../README.md", {LEAVES}',
        ),
    },
    {
        "name": "include-bytes-leaves",
        **one_file(
            'const README: &[u8] = include_bytes!("../../../README.md");\n',
            f'include_bytes! reads "../../../README.md", {LEAVES}',
        ),
    },
    {
        "name": "include-leaves",
        **one_file(
            'include!("../../../tests/support/shared.rs");\n',
            f'include! reads "../../../tests/support/shared.rs", {LEAVES}',
        ),
    },
    {
        "name": "multi-line-call-leaves",
        **one_file(
            'const README: &str = include_str!(\n    "../../../README.md"\n);\n',
            f'include_str! reads "../../../README.md", {LEAVES}',
        ),
    },
    # --- the path is resolved, not pattern-matched: no `../` here, and it still leaves.
    {
        "name": "absolute-path-leaves",
        **one_file(
            'const HOSTS: &str = include_str!("/etc/hosts");\n',
            f'include_str! reads "/etc/hosts", {LEAVES}',
        ),
    },
    # --- this one ends inside crates/assay-cli, by naming the directory on the way back in. It
    #     compiles in the workspace and not from a tarball, which unpacks as assay-cli-<version>.
    {
        "name": "leaves-and-re-enters",
        **one_file(
            'const MAIN: &str = include_str!("../../assay-cli/src/main.rs");\n',
            f'include_str! reads "../../assay-cli/src/main.rs", {LEAVES}',
        ),
    },
    # --- concat! and env!("CARGO_MANIFEST_DIR") are resolved; the base tree holds the inside twin.
    {
        "name": "manifest-dir-leaves",
        **one_file(
            "const README: &str =\n"
            '    include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../README.md"));\n',
            f'include_str! reads "<CARGO_MANIFEST_DIR>/../../README.md", {LEAVES}',
            line=2,
        ),
    },
    {
        "name": "manifest-dir-sibling-leaves",
        **one_file(
            'const X: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "-data/x.txt"));\n',
            f'include_str! reads "<CARGO_MANIFEST_DIR>-data/x.txt", {LEAVES}',
        ),
    },
    # --- cargo ships files, not directories: `temporary/..` needs tests/temporary in the tarball,
    #     and here its only file is excluded. A `..` after a directory name is refused whether or
    #     not that directory survives, so the check never has to decide which ones do.
    {
        "name": "dot-dot-after-directory-refused",
        "tree": {
            PKG + "Cargo.toml": manifest(
                ["tests/workspace_only.rs", "tests/temporary/not_shipped.txt"]
            ),
            PKG + "tests/temporary/not_shipped.txt": "the only file under tests/temporary\n",
            PKG + "tests/notes.md": "notes\n",
            PKG + "tests/escape.rs": 'const N: &str = include_str!("temporary/../notes.md");\n',
        },
        "findings": [
            f'tests/escape.rs:1: include_str! {REFUSED}: ".." follows the directory name '
            f'"temporary", {CLIMBS_BACK}'
        ],
    },
    {
        "name": "manifest-dir-dot-dot-after-directory-refused",
        **one_file(
            "const N: &str = include_str!(concat!(\n"
            '    env!("CARGO_MANIFEST_DIR"),\n'
            '    "/schemas/../src/notes.md"\n'
            "));\n",
            f'include_str! {REFUSED}: ".." follows the directory name "schemas", {CLIMBS_BACK}',
        ),
    },
    # --- what the check cannot place is refused, never passed.
    {
        "name": "other-env-refused",
        **one_file(
            'include!(concat!(env!("OUT_DIR"), "/generated.rs"));\n',
            f'include! {REFUSED}: env!("OUT_DIR") is not a location this check knows',
        ),
    },
    {
        "name": "manifest-dir-not-first-refused",
        **one_file(
            'const X: &str = include_str!(concat!("../", env!("CARGO_MANIFEST_DIR")));\n',
            f'include_str! {REFUSED}: env!("CARGO_MANIFEST_DIR") is not at the start of the path',
        ),
    },
    {
        "name": "computed-path-refused",
        **one_file(
            "const X: &str = include_str!(fixture_path!());\n",
            f"include_str! {REFUSED}: it is not a string literal, concat! or "
            'env!("CARGO_MANIFEST_DIR")',
        ),
    },
    {
        "name": "backslash-refused",
        **one_file(
            'const X: &str = include_str!("fixtures\\\\data.bin");\n',
            f"include_str! {REFUSED}: it contains a backslash",
        ),
    },
    {
        "name": "unreadable-source-refused",
        **one_file(
            "/* this comment never closes\nconst X: u8 = 0;\n",
            "cannot be read as Rust: unterminated block comment",
        ),
    },
    # --- inside the package is necessary, not sufficient: the file read must itself be packaged.
    {
        "name": "reads-excluded-file",
        **one_file(
            'const OTHER: &str = include_str!("workspace_only.rs");\n',
            'include_str! reads "workspace_only.rs", which `exclude` keeps out of the package '
            "(tests/workspace_only.rs)",
        ),
    },
    {
        "name": "reads-missing-file",
        **one_file(
            'const ABSENT: &str = include_str!("fixtures/absent.txt");\n',
            'include_str! reads "fixtures/absent.txt", which is not a file in the package '
            "(tests/fixtures/absent.txt)",
        ),
    },
    # --- what rustc compiles as Rust must be a file this check reads for its own reads. It lexes
    #     packaged .rs files, so include! and #[path] may name only those: body.inc would hide a
    #     read that leaves the package.
    {
        "name": "include-non-rust-target-refused",
        "tree": {
            PKG + "tests/escape.rs": 'include!("sub/body.inc");\n',
            PKG + "tests/sub/body.inc": 'const R: &str = include_str!("../../../../README.md");\n',
        },
        "findings": [
            f'tests/escape.rs:1: include! reads "sub/body.inc", {NOT_RUST} (tests/sub/body.inc)'
        ],
    },
    {
        "name": "path-attr-non-rust-target-refused",
        "tree": {
            PKG + "tests/escape.rs": '#[path = "support/helper.inc"]\nmod helper;\n',
            PKG + "tests/support/helper.inc": "pub fn help() {}\n",
        },
        "findings": [
            f'tests/escape.rs:1: #[path] reads "support/helper.inc", {NOT_RUST} '
            "(tests/support/helper.inc)"
        ],
    },
    # --- the control: an included .rs file is read in turn, from its own directory, as rustc
    #     reads it. "../../src/notes.md" is inside from tests/sub and would leave from tests/.
    {
        "name": "included-rust-file-read-from-its-own-directory",
        "tree": {
            PKG + "tests/escape.rs": 'include!("sub/body.rs");\n',
            PKG + "tests/sub/body.rs": 'const N: &str = include_str!("../../src/notes.md");\n',
        },
        "prints": ["Publish-shape guardrail OK: every file"],
    },
    # --- #[path] is held to the same rule by the same function.
    {
        "name": "path-attr-leaves",
        **one_file(
            '#[path = "../../../tests/support/shared.rs"]\nmod shared;\n',
            f'#[path] reads "../../../tests/support/shared.rs", {LEAVES}',
        ),
    },
    {
        "name": "path-attr-leaves-and-re-enters",
        **one_file(
            '#[path = "../../assay-cli/tests/support/helper.rs"]\nmod helper;\n',
            f'#[path] reads "../../assay-cli/tests/support/helper.rs", {LEAVES}',
        ),
    },
    {
        "name": "cfg-attr-path-leaves",
        **one_file(
            '#[cfg_attr(unix, path = "../../../tests/support/shared.rs")]\nmod shared;\n',
            f'#[path] reads "../../../tests/support/shared.rs", {LEAVES}',
        ),
    },
    # --- inside `mod nested { }` rustc reads tests/nested/helper.rs, which does not exist here,
    #     while tests/helper.rs does. A #[path] that is not at file level is refused, not modelled.
    {
        "name": "path-attr-in-block-refused",
        "tree": {
            PKG + "tests/helper.rs": "pub fn help() {}\n",
            PKG + "tests/escape.rs": 'mod nested {\n    #[path = "helper.rs"]\n    mod helper;\n}\n',
        },
        "findings": [f"tests/escape.rs:2: #[path] {REFUSED}: {NOT_FILE_LEVEL}"],
    },
    # --- a macro's path takes its value from each call; the base tree holds the inside twin.
    {
        "name": "macro-argument-leaves",
        **embedded_plus(
            'pub const OUT: &str = packaged_schema!("../../../README.md");\n',
            "pub const OUT",
            f'include_str! reads "<CARGO_MANIFEST_DIR>/schemas/../../../README.md", {LEAVES}',
        ),
    },
    {
        "name": "macro-relative-path-refused",
        **embedded_plus(
            "macro_rules! relative {\n"
            "    () => {\n"
            '        include_str!("notes.md")\n'
            "    };\n"
            "}\n"
            "pub const REL: &str = relative!();\n",
            'include_str!("notes.md")\n    };',
            f"include_str! {REFUSED}: inside macro_rules! a relative path is read from the "
            'file that invokes the macro; root it at env!("CARGO_MANIFEST_DIR")',
        ),
    },
    {
        "name": "macro-shape-refused",
        **embedded_plus(
            "macro_rules! by_expr {\n"
            "    ($name:expr) => {\n"
            '        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/by-expr/", $name))\n'
            "    };\n"
            "}\n"
            'pub const BY_EXPR: &str = by_expr!("report.json");\n',
            '"/by-expr/"',
            f"include_str! {REFUSED}: macro by_expr is not a single rule taking one literal",
        ),
    },
    {
        "name": "macro-non-string-argument-refused",
        **embedded_plus(
            "pub const SEVEN: &str = packaged_schema!(7);\n",
            "pub const SEVEN",
            f"include_str! {REFUSED}: macro packaged_schema is invoked with something other "
            "than one string literal",
        ),
    },
    {
        "name": "macro-never-invoked-refused",
        "tree": {
            PKG + "src/embedded.rs": EMBEDDED.replace(
                'pub const REPORT: &str = packaged_schema!("report.json");\n', ""
            )
        },
        "findings": [
            f"src/embedded.rs:{line_of(EMBEDDED, 'include_str!(concat!')}: include_str! {REFUSED}: "
            "macro packaged_schema is never invoked, so its path has no value to check"
        ],
    },
    # --- `exclude` is read as a list of exact file paths, and an entry it cannot read is refused.
    {
        "name": "exclude-entry-is-a-pattern",
        "tree": {PKG + "Cargo.toml": manifest(["tests/workspace_only.rs", "tests/*.tmp"])},
        "findings": [
            'Cargo.toml: exclude entry "tests/*.tmp" is not the path of one file in the package'
        ],
    },
    # --- a file can carry this literal name, and cargo would still read the entry as a character
    #     class that matches tests/odd1.rs instead. Existing is not enough to make it a path.
    {
        "name": "exclude-entry-is-a-character-class",
        "tree": {
            PKG + "Cargo.toml": manifest(["tests/workspace_only.rs", "tests/odd[1].rs"]),
            PKG + "tests/odd[1].rs": "// a file whose name reads as a pattern\n",
        },
        "findings": [
            'Cargo.toml: exclude entry "tests/odd[1].rs" is not the path of one file in the package'
        ],
    },
    {
        "name": "exclude-entry-names-no-file",
        "tree": {PKG + "Cargo.toml": manifest(["tests/workspace_only.rs", "tests/renamed.rs"])},
        "findings": [
            'Cargo.toml: exclude entry "tests/renamed.rs" is not the path of one file in the package'
        ],
    },
    # --- a plain `mod x;` also reads a file at compile time. The check does not resolve module
    #     paths; it holds `exclude` to the one shape a module cannot reach from elsewhere in the
    #     crate, a test target directly under tests/, and refuses a module named like one.
    {
        "name": "exclude-entry-is-a-module-file",
        "tree": {
            PKG + "Cargo.toml": manifest(["tests/workspace_only.rs", "tests/common/mod.rs"]),
            PKG + "tests/common/mod.rs": "pub fn common() {}\n",
            PKG + "tests/uses_common.rs": "mod common;\n",
        },
        "findings": [
            'Cargo.toml: exclude entry "tests/common/mod.rs" is a .rs file other than a test '
            "target directly under tests/, so a module may still name it"
        ],
    },
    {
        "name": "mod-names-excluded-test-target",
        "tree": {PKG + "tests/escape.rs": "mod workspace_only;\n"},
        "findings": [
            "tests/escape.rs:1: mod workspace_only; may name tests/workspace_only.rs, which "
            "`exclude` keeps out of the package"
        ],
    },
    # --- the control: an inline module reads no file, whatever its name.
    {
        "name": "inline-mod-named-like-excluded-test-target",
        "tree": {PKG + "tests/escape.rs": "mod workspace_only {\n    pub fn inline() {}\n}\n"},
        "prints": ["Publish-shape guardrail OK: every file"],
    },
    {
        "name": "mod-raw-identifier-names-excluded-test-target",
        "tree": {PKG + "tests/escape.rs": "pub(crate) mod r#workspace_only;\n"},
        "findings": [
            "tests/escape.rs:1: mod workspace_only; may name tests/workspace_only.rs, which "
            "`exclude` keeps out of the package"
        ],
    },
    {
        "name": "mod-from-macro-refused",
        **one_file(
            "macro_rules! module {\n"
            "    ($name:ident) => {\n"
            "        mod $name;\n"
            "    };\n"
            "}\n"
            "module!(workspace_only);\n",
            "a macro declares a module by metavariable, so this check cannot tell which file it "
            "reads",
            line=3,
        ),
    },
    # --- an include macro imported under another name is invoked by a name this check does not
    #     look for, so the import is refused rather than followed.
    {
        "name": "include-macro-renamed-by-use-refused",
        **one_file(
            "use std::include_str as inc;\n"
            'pub const A: &str = inc!("../../../README.md");\n',
            "a use imports include_str under another name, so this check cannot tell where it "
            "is invoked",
        ),
    },
    {
        "name": "include-macro-renamed-in-use-group-refused",
        **one_file(
            "pub(crate) use ::core::{\n"
            "    include_bytes as raw,\n"
            "};\n"
            'pub const A: &[u8] = raw!("../../../README.md");\n',
            "a use imports include_bytes under another name, so this check cannot tell where it "
            "is invoked",
            line=2,
        ),
    },
    # --- the controls: an import that keeps the name is read where the macro is invoked, and a
    #     name followed by `as` outside a `use` is a cast, not an import.
    {
        "name": "include-macro-imported-unrenamed",
        "tree": {
            PKG + "tests/escape.rs": "use std::include_str;\n"
            'pub const A: &str = include_str!("../schemas/report.json");\n'
        },
        "prints": ["Publish-shape guardrail OK: every file"],
    },
    {
        "name": "variable-named-like-include-macro-cast",
        "tree": {
            PKG + "tests/escape.rs": "use std::fmt;\n"
            "pub fn widen() -> u32 {\n"
            "    let include = 1u8;\n"
            "    include as u32\n"
            "}\n"
        },
        "prints": ["Publish-shape guardrail OK: every file"],
    },
    # --- the same refusal for a macro of this crate that reads a file: its calls are found by
    #     its own name. Renaming a macro that reads nothing is not refused.
    {
        "name": "reading-macro-renamed-by-use-refused",
        **embedded_plus(
            "pub(crate) use packaged_schema as schema;\n"
            'pub const AGAIN: &str = schema!("../../../README.md");\n',
            "packaged_schema as schema",
            "a use imports packaged_schema under another name, so this check cannot tell where "
            "it is invoked",
        ),
    },
    {
        "name": "non-reading-macro-renamed-by-use",
        "tree": {
            PKG + "tests/escape.rs": "macro_rules! twice {\n"
            "    ($e:expr) => {\n"
            "        $e + $e\n"
            "    };\n"
            "}\n"
            "pub(crate) use twice as double;\n"
            "pub const FOUR: u32 = double!(2);\n"
        },
        "prints": ["Publish-shape guardrail OK: every file"],
    },
    # --- a raw identifier names the same attribute or macro as the plain one.
    {
        "name": "raw-identifier-path-attribute-read",
        **one_file(
            '#[r#path = "../../../outside.rs"]\nmod outside;\n',
            f'#[path] reads "../../../outside.rs", {LEAVES}',
        ),
    },
    {
        "name": "raw-identifier-cfg-attr-path-read",
        **one_file(
            '#[r#cfg_attr(all(), path = "../../../outside.rs")]\nmod outside;\n',
            f'#[path] reads "../../../outside.rs", {LEAVES}',
        ),
    },
    {
        "name": "raw-identifier-macro-name-read-as-macro",
        **one_file(
            "macro_rules! r#relative {\n"
            "    () => {\n"
            '        include_str!("notes.md")\n'
            "    };\n"
            "}\n"
            "pub const REL: &str = relative!();\n",
            f"include_str! {REFUSED}: inside macro_rules! a relative path is read from the "
            'file that invokes the macro; root it at env!("CARGO_MANIFEST_DIR")',
            line=3,
        ),
    },
    # --- cargo picks the package's files by more than `exclude`. What this check does not
    #     read in the manifest, and a directory cargo leaves out on its own, is refused.
    {
        "name": "nested-manifest-refused",
        "tree": {
            PKG + "tests/fixtures/subpkg/Cargo.toml": (
                '[package]\nname = "subpkg"\nversion = "0.0.0"\n'
            ),
            PKG + "tests/fixtures/subpkg/data.txt": "data\n",
            PKG + "tests/escape.rs": (
                'pub const D: &str = include_str!("fixtures/subpkg/data.txt");\n'
            ),
        },
        "findings": [
            "tests/fixtures/subpkg/Cargo.toml: a nested Cargo.toml makes cargo leave its "
            "directory out of the package, which this check does not model"
        ],
    },
    {
        "name": "exclude-entry-single-quoted-refused",
        "tree": {
            PKG + "Cargo.toml": manifest(["tests/workspace_only.rs"]).replace(
                '    "tests/workspace_only.rs",\n',
                "    \"tests/workspace_only.rs\",\n    'tests/fixtures/data.bin',\n",
            )
        },
        "findings": [
            "Cargo.toml: an `exclude` entry is not a double-quoted string, which is the only "
            "form this check reads"
        ],
    },
    {
        "name": "manifest-include-key-refused",
        "tree": {
            PKG + "Cargo.toml": manifest(["tests/workspace_only.rs"]).replace(
                'version = "0.0.0"\n', 'version = "0.0.0"\ninclude = ["src/**", "Cargo.toml"]\n'
            )
        },
        "findings": ["Cargo.toml: `include` is set, and this check reads only `exclude`"],
    },
    *[
        {
            "name": f"manifest-{name}-exclude",
            "tree": {
                PKG + "Cargo.toml": manifest(["tests/workspace_only.rs"]).replace("exclude =", key + " ="),
                PKG + "tests/workspace_only.rs": "// excluded fixture",
                PKG + "tests/escape.rs": 'const OTHER: &str = include_str!("workspace_only.rs");',
            },
            "findings": [
                'tests/escape.rs:1: include_str! reads "workspace_only.rs", which `exclude` keeps '
                'out of the package (tests/workspace_only.rs)'
            ],
        }
        for name, key in [("indented", "  exclude"), ("quoted", '"exclude"'), ("literal", "'exclude'")]
    ],
    {
        "name": "manifest-quoted-include-key-refused",
        "tree": {
            PKG + "Cargo.toml": manifest(["tests/workspace_only.rs"]).replace(
                "[package]", '[package]\n"include" = ["src/**"]'
            )
        },
        "findings": ["Cargo.toml: `include` is set, and this check reads only `exclude`"],
    },
    {
        "name": "exclude-not-a-list-refused",
        "tree": {
            PKG + "Cargo.toml": (
                "[package]\n"
                'name = "assay-cli"\n'
                'version = "0.0.0"\n'
                "exclude.workspace = true\n"
                "\n"
                "[dependencies]\n"
                "internal = { workspace = true, optional = true }\n"
            )
        },
        "findings": [
            "Cargo.toml: `exclude` is not written as a list of strings, which is the only form "
            "this check reads",
            f'tests/workspace_only.rs:1: #[path] reads "../../../tests/support/shared.rs", {LEAVES}',
            f'tests/workspace_only.rs:3: include_str! reads "../../../README.md", {LEAVES}',
        ],
    },
    # --- a unit test under src/ cannot be excluded. It is refused unless recorded, and the
    #     record is held to what it says.
    {
        "name": "unit-test-read-unlisted",
        "tree": {PKG + "src/embedded.rs": UNIT_TEST_TEXT},
        "findings": [UNIT_TEST_FINDING],
    },
    {
        "name": "unit-test-reads-listed",
        "tree": {
            PKG + "src/embedded.rs": UNIT_TEST_TEXT,
            PKG + "src/round_trip.rs": TEST_ONLY_FILE,
            KNOWN: "# two shapes of test-only code\n"
            "src/embedded.rs ../../../docs/guide.md\n"
            "src/round_trip.rs ../../../docs/guide.md\n",
        },
        "prints": [
            "Publish-shape guardrail OK: every file",
            "KNOWN, NOT FIXED: 2 unit-test read(s) under src/ leave the package",
        ],
    },
    {
        "name": "known-entry-stale",
        "tree": {KNOWN: "src/embedded.rs ../../../docs/guide.md\n"},
        "findings": [
            'known escapes line 1: src/embedded.rs "../../../docs/guide.md" matches no read that '
            "leaves the package"
        ],
    },
    {
        "name": "known-entry-production-read",
        "tree": {
            PKG + "src/embedded.rs": PRODUCTION_TEXT,
            KNOWN: "src/embedded.rs ../../../docs/guide.md\n",
        },
        "findings": [
            PRODUCTION_FINDING,
            'known escapes line 1: src/embedded.rs "../../../docs/guide.md" is not inside '
            "#[cfg(test)], so it cannot be recorded",
        ],
    },
    # --- `#![cfg(test)]` inside an inline module gates that module, not the file: the production
    #     read beside it stays a production read.
    {
        "name": "known-entry-inner-cfg-in-module",
        "tree": {
            PKG + "src/embedded.rs": INNER_CFG_TEXT,
            KNOWN: "src/embedded.rs ../../../docs/guide.md\n",
        },
        "findings": [
            INNER_CFG_FINDING,
            'known escapes line 1: src/embedded.rs "../../../docs/guide.md" is not inside '
            "#[cfg(test)], so it cannot be recorded",
        ],
    },
    *[
        {
            "name": f"known-entry-inner-cfg-in-{name}",
            "tree": {
                PKG + "src/embedded.rs": prefix + "\n" + PRODUCTION_READ,
                KNOWN: "src/embedded.rs ../../../docs/guide.md\n",
            },
            "findings": [
                f'src/embedded.rs:2: include_str! reads "../../../docs/guide.md", {LEAVES}',
                'known escapes line 1: src/embedded.rs "../../../docs/guide.md" is not inside '
                "#[cfg(test)], so it cannot be recorded",
            ],
        }
        for name, prefix in [
            ("parens", "const _: &str = stringify!(#![cfg(test)]);"),
            ("brackets", "const _: &str = stringify![#![cfg(test)]];"),
        ]
    ],
    *[
        {
            "name": f"shebang-{name}",
            **one_file(
                prefix + "\n" + PRODUCTION_READ + "// */\n",
                "cannot be read as Rust: unsupported shebang or inner attribute prefix",
            ),
        }
        for name, prefix in [
            ("attribute", "#!/usr/bin/env rust-script #![cfg(test)]"),
            ("comment", "#!/usr/bin/env rust-script /*"),
            ("bom-comment", "\ufeff#!/usr/bin/env rust-script /*"),
        ]
    ],
    # --- a read a macro expands is never test-only, even when macro and call both sit in a test
    #     module: the definition site does not say where every call is.
    {
        "name": "known-entry-macro-expanded-read",
        "tree": {
            PKG + "src/embedded.rs": MACRO_TEST_TEXT,
            KNOWN: f"src/embedded.rs {MACRO_TEST_PATH}\n",
        },
        "findings": [
            MACRO_TEST_FINDING,
            f'known escapes line 1: src/embedded.rs "{MACRO_TEST_PATH}" is not inside '
            "#[cfg(test)], so it cannot be recorded",
        ],
    },
    {
        "name": "known-entry-test-target",
        "tree": {
            PKG + "tests/escape.rs": 'const README: &str = include_str!("../../../README.md");\n',
            KNOWN: "tests/escape.rs ../../../README.md\n",
        },
        "findings": [
            f'tests/escape.rs:1: include_str! reads "../../../README.md", {LEAVES}',
            "known escapes line 1: tests/escape.rs is not under src/; a test target is kept out "
            "with exclude",
        ],
    },
    {
        "name": "known-entry-malformed",
        "tree": {KNOWN: "# a comment is fine\nsrc/embedded.rs\n"},
        "findings": ['known escapes line 2: expected "<file> <path>"'],
    },
]

def run_case(case, scratch):
    tree = scratch / case["name"]
    files = dict(BASE)
    files.update(case.get("tree", {}))
    for rel, content in files.items():
        target = tree / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content, encoding="utf-8")
    check = tree / "scripts" / "ci" / CHECK.name
    check.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(CHECK, check)
    subprocess.run(
        ["git", "-c", "init.defaultBranch=main", "init", "--quiet", str(tree)],
        check=True,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    proc = subprocess.run(
        ["bash", str(check)],
        cwd=tree,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )
    got = sorted(line[4:] for line in proc.stdout.splitlines() if line.startswith("  - "))
    want = sorted(case.get("findings", []))
    problems = []
    if "Traceback" in proc.stderr:
        problems.append("the check crashed instead of answering")
    if want:
        if proc.returncode != 1:
            problems.append(f"exit status {proc.returncode}, expected 1")
        if "Publish-shape guardrail FAILED." not in proc.stdout:
            problems.append("no FAILED banner")
    elif proc.returncode != 0:
        problems.append(f"exit status {proc.returncode}, expected 0")
    if got != want:
        problems.append("findings differ")
        problems.extend(f"  missing:    {line}" for line in want if line not in got)
        problems.extend(f"  undeclared: {line}" for line in got if line not in want)
    for text in case.get("prints", []):
        if text not in proc.stdout:
            problems.append(f"output lacks: {text}")
    return problems, proc


failed = []
executed = 0
with tempfile.TemporaryDirectory(prefix="assay-cli-publish-shape.") as scratch:
    for case in CASES:
        problems, proc = run_case(case, Path(scratch))
        executed += 1
        if problems:
            failed.append(case["name"])
            print(f"FAIL {case['name']}")
            for problem in problems:
                print(f"       {problem}")
            for stream in (proc.stdout, proc.stderr):
                for line in stream.splitlines()[-12:]:
                    print(f"       | {line}")
        else:
            print(f"ok   {case['name']}")

print()
print(f"executed {executed} of {len(CASES)} case(s), {len(failed)} failed")
if failed or executed != len(CASES):
    print("Publish-shape self-test FAILED: " + ", ".join(failed))
    sys.exit(1)
print("Publish-shape self-test OK.")
PY
