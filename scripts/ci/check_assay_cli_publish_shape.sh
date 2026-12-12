#!/usr/bin/env bash
# Guardrail: assay-cli must be packageable to crates.io.
#
# Background. PR #1325 (Slice 6B) introduced direct dependencies in
# crates/assay-cli/Cargo.toml on the internal `assay-runner-{schema,core,linux}`
# crates, all of which are `publish = false`. cargo publish only ran on tag
# push, so the failure mode surfaced after merge during the v3.11.0 release
# attempt as `no matching package named "assay-runner-core" found`.
#
# This script statically verifies the shape that matters at PR time:
# every dependency in crates/assay-cli/Cargo.toml that targets a workspace
# crate marked `publish = false` MUST be `optional = true`. Optional deps
# stay out of the published manifest unless their gating feature is
# activated, and the publish pipeline activates only `tui,sim` for
# `assay-cli` (no `runner`).
#
# Fail-fast policy: if a future PR adds a non-optional dep on a publish=false
# crate to assay-cli, this script fails on the PR — not after tag push.
#
# It also verifies a second shape, described where it is checked below: every
# file a packaged source reads at compile time, by `#[path]` or by an include
# macro, must itself be in the package. scripts/ci/test_assay_cli_publish_shape.sh
# is the self-test for that rule.

set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

python3 - <<'PY'
import re
import sys
from pathlib import Path

ROOT = Path(".")
CLI_MANIFEST = ROOT / "crates" / "assay-cli" / "Cargo.toml"

# 1. Discover every workspace member's publish-ability.
workspace_root = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
members_block = re.search(
    r"(?ms)^members\s*=\s*\[(.+?)\]",
    workspace_root,
)
if not members_block:
    sys.exit("ERROR: could not find workspace members in root Cargo.toml")

members = [
    m.strip(' "')
    for m in re.findall(r'"([^"]+)"', members_block.group(1))
]

publish_false = set()
for member_path in members:
    manifest = ROOT / member_path / "Cargo.toml"
    if not manifest.exists():
        continue
    text = manifest.read_text(encoding="utf-8")
    if re.search(r"(?m)^\s*publish\s*=\s*false\s*$", text):
        # Extract the crate name from the [package] table.
        name_match = re.search(r'(?ms)^\[package\][^\[]*?\bname\s*=\s*"([^"]+)"', text)
        if name_match:
            publish_false.add(name_match.group(1))

if not publish_false:
    sys.exit("ERROR: detected no publish = false workspace crates — heuristic broken?")

# 2. Parse assay-cli's [dependencies] table for entries that reference any
#    of those crates and are NOT marked optional = true.
cli_text = CLI_MANIFEST.read_text(encoding="utf-8")

# Restrict to the [dependencies] table; skip [dev-dependencies] and target-
# specific tables (those are not published into the runtime dep set in a way
# that triggers the failure mode we care about).
dep_section_match = re.search(
    r"(?ms)^\[dependencies\]\s*$(.+?)(?=^\[|\Z)",
    cli_text,
)
if not dep_section_match:
    sys.exit("ERROR: could not find [dependencies] in assay-cli/Cargo.toml")

dep_section = dep_section_match.group(1)

bad = []
for crate in sorted(publish_false):
    # Match lines like:
    #   assay-runner-core = { workspace = true }
    #   assay-runner-core = { workspace = true, optional = true }
    #   assay-runner-core.workspace = true
    pattern = re.compile(
        rf"(?m)^\s*{re.escape(crate)}\s*(?:=\s*\{{(?P<inline>[^}}]*)\}}|\.workspace\s*=\s*true)\s*$"
    )
    for match in pattern.finditer(dep_section):
        inline = match.group("inline") or ""
        if "optional" in inline and re.search(r"optional\s*=\s*true", inline):
            continue
        bad.append((crate, match.group(0).strip()))

if bad:
    print("Publish-shape guardrail FAILED.")
    print()
    print("crates/assay-cli/Cargo.toml has non-optional dependencies on workspace")
    print("crates that are publish = false. cargo publish for assay-cli will")
    print("fail at release time with 'no matching package named ... found'.")
    print()
    print("Either mark each offending dep `optional = true` behind a non-default")
    print("feature, or remove the dependency. See CHANGELOG entry for v3.11.1 and")
    print("the `runner` feature in crates/assay-cli/Cargo.toml for the canonical")
    print("pattern.")
    print()
    print("Offending entries:")
    for crate, line in bad:
        print(f"  - {crate}: {line}")
    sys.exit(1)

print("Publish-shape guardrail OK: assay-cli has no non-optional deps on")
print(f"publish = false crates ({len(publish_false)} workspace crates checked).")

# 3. Every file a packaged source reads at compile time must itself be packaged.
#
# Background. crates/assay-cli/tests/e2e_mcp_wrap_assert_cmd.rs includes the shared
# JSON-RPC test plumbing from crates/assay-mcp-server/tests/jsonrpc_conn/mod.rs so the
# repo holds one timeout implementation rather than two. `cargo package` copies only the
# package's own files, so shipping that file would put a test target in the crate that
# cannot compile at all -- `couldn't read tests/../../assay-mcp-server/...` -- for anyone
# running `cargo test` on the crates.io source. It is kept out with `exclude`.
#
# `exclude` is silent when it matches nothing: rename the file, or add a second test that
# reaches outside, and the broken tarball comes back with no warning from cargo. That makes
# the fix a point-in-time patch rather than a guarantee, which is what this check converts
# it into. Static on purpose, like the dependency check above: it answers at PR time and
# needs no network, no lockfile resolution, and no built target dir.
#
# cargo publish itself is NOT what this protects -- its verification step builds lib and
# bins only, never test targets, so an unbuildable test target does not fail the release.
# Downstream `cargo test` is what breaks: distro packagers, vendoring audits, cargo vendor.
#
# A source names another file at compile time in three ways: a `#[path]` attribute, the
# `include!`, `include_str!` and `include_bytes!` macros, and a plain `mod x;`. The check first
# looked at `#[path]` alone, and tests that read a document or a sibling crate's source with
# `include_str!` shipped in the published crate for as long as nothing looked.
#
# Each shape of a read as written, or of how the manifest picks the package's files, that this
# check does not model is refused rather than modelled, so that what it accepts stays a short
# list. One class is out of its reach: see "Not covered" below.
#
# - A path is followed step by step from the file that names it, never judged by where it ends
#   up. A path that climbs out of the package and names `assay-cli` on the way back in resolves
#   inside the workspace and nowhere in a tarball, which unpacks as `assay-cli-<version>`.
# - `..` may only lead a path. After a directory name it is refused: `temporary/..` needs
#   `temporary` in the tarball, and cargo packages files, not directories.
# - `concat!` and `env!("CARGO_MANIFEST_DIR")` are resolved; the latter is the package root.
# - A macro's path takes its value from each call, for the one shape modelled: a single rule
#   taking one literal, with the path rooted at the package root. A relative path inside
#   `macro_rules!` is refused, because rustc reads it from whichever file invokes the macro.
# - A `#[path]` that is not at file level is refused. Inside a block rustc resolves it from the
#   enclosing modules.
# - Anything else -- another `env!`, a computed path -- is refused. A path this check cannot
#   place is a finding, never a pass.
# - The include macros, and each macro of this crate that reads a file, are found by their own
#   names, so a `use` that imports one under another name (`use std::include_str as inc;`) is
#   refused: it would be invoked as `inc!`. A raw identifier (`r#path`, `macro_rules! r#name`)
#   is read as the name it spells.
# - The manifest is read in one form: `exclude = [ ... ]` holding double-quoted strings. An
#   `include` key, an inherited `exclude.workspace`, and a single-quoted entry are refused. A
#   directory holding its own Cargo.toml is refused too: cargo leaves it out of the package.
# - Landing inside the package is necessary, not sufficient: the file read must exist and must
#   not itself be excluded. What `include!` and `#[path]` name must be a `.rs` file, because
#   rustc compiles it and this check reads only `.rs` files for what they read in turn.
# - Plain modules are not resolved. `exclude` may leave out a `.rs` file only when it is a test
#   target directly under tests/, and a `mod x;` anywhere is refused when tests/x.rs is
#   excluded. That over-approximates: it can refuse a module that would resolve elsewhere.
#
# Not covered:
# - A read that a macro assembles from its arguments: a macro invoked through a metavariable
#   (`$m!($p)`), a `#[path]` or a `use` holding one (`#[path = $p]`, `use std::$m as $a;`), or
#   a `mod` built from separate tokens. This check reads tokens as they are written and does not
#   expand macros; the files rustc records in a target's dep-info would be the complete answer.
# - A file git ignores, which cargo leaves out too. This check does not ask git.
# - A file opened at run time. That compiles from a tarball and fails when the test runs, which
#   is a different defect from a target that cannot compile.
CLI_DIR = ROOT / "crates" / "assay-cli"
KNOWN_ESCAPES = "scripts/ci/assay_cli_publish_shape_known_escapes.txt"
INCLUDE_MACROS = ("include", "include_str", "include_bytes")
COMPILED = ("include!", "#[path]")  # reads rustc compiles as Rust, not as data
TEST_TARGET = re.compile(r"tests/[^/]+\.rs")
CLOSERS = {"(": ")", "[": "]", "{": "}"}
ROOTED = object()  # env!("CARGO_MANIFEST_DIR") in a path
ROOTED_AS_WRITTEN = "<CARGO_MANIFEST_DIR>"
CFG_TEST = [("p", "["), ("id", "cfg"), ("p", "("), ("id", "test"), ("p", ")"), ("p", "]")]
ARROW = [("p", ")"), ("p", "="), ("p", ">")]  # closes a macro matcher: `) =>`


class Unreadable(Exception):
    """A source this check cannot tokenise. A finding, never a pass."""

    def __init__(self, line, reason):
        super().__init__(reason)
        self.line, self.reason = line, reason


class Refused(Exception):
    """A path this check cannot place. A finding, never a pass."""


RAW_STRING = re.compile(r'(?:br|cr|r)(#*)"')
IDENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
NUMBER = re.compile(r"[0-9][0-9A-Za-z_]*")
ESCAPES = {"n": "\n", "r": "\r", "t": "\t", "0": "\0", "\\": "\\", '"': '"', "'": "'"}


def lex(text):
    """Rust source as (kind, value, line) tokens: identifiers, string literals, punctuation.

    Comments, char literals and lifetimes are dropped and a string literal is one opaque token,
    so text that only mentions a read -- in a comment, or quoted by a test -- is never taken
    for one.
    """
    # A shebang is not Rust. Tokenising it can turn its text into a comment
    # that hides a real read. Only accept an unambiguous inner attribute here.
    text = text.removeprefix("\ufeff")
    if text.startswith("#!") and not text.startswith("#!["):
        raise Unreadable(1, "unsupported shebang or inner attribute prefix")
    tokens = []
    i, line, end = 0, 1, len(text)
    while i < end:
        ch = text[i]
        if ch == "\n":
            line += 1
            i += 1
            continue
        if ch.isspace():
            i += 1
            continue
        if text.startswith("//", i):
            newline = text.find("\n", i)
            i = end if newline < 0 else newline
            continue
        if text.startswith("/*", i):
            depth, j = 1, i + 2
            while depth:
                opener, closer = text.find("/*", j), text.find("*/", j)
                if closer < 0:
                    raise Unreadable(line, "unterminated block comment")
                if 0 <= opener < closer:
                    depth, j = depth + 1, opener + 2
                else:
                    depth, j = depth - 1, closer + 2
            line += text.count("\n", i, j)
            i = j
            continue
        raw = RAW_STRING.match(text, i)
        if raw:
            terminator = '"' + raw.group(1)
            close = text.find(terminator, raw.end())
            if close < 0:
                raise Unreadable(line, "unterminated raw string")
            tokens.append(("str", text[raw.end() : close], line))
            line += text.count("\n", raw.end(), close)
            i = close + len(terminator)
            continue
        if ch == '"' or (ch in "bc" and text.startswith('"', i + 1)):
            opened_on, value = line, []
            j = i + (1 if ch == '"' else 2)
            while True:
                if j >= end:
                    raise Unreadable(opened_on, "unterminated string literal")
                c = text[j]
                if c == '"':
                    break
                if c != "\\":
                    line += c == "\n"
                    value.append(c)
                    j += 1
                    continue
                escaped = text[j + 1 : j + 2]
                try:
                    if escaped in ESCAPES and escaped:
                        value.append(ESCAPES[escaped])
                        j += 2
                    elif escaped == "x":
                        value.append(chr(int(text[j + 2 : j + 4], 16)))
                        j += 4
                    elif escaped == "u":
                        brace = text.index("}", j)
                        value.append(chr(int(text[j + 3 : brace], 16)))
                        j = brace + 1
                    elif escaped == "\n":  # a continuation: the newline and the indent vanish
                        j += 1
                        while j < end and text[j].isspace():
                            line += text[j] == "\n"
                            j += 1
                    else:
                        raise ValueError(escaped)
                except ValueError:
                    raise Unreadable(line, "unreadable string escape") from None
            tokens.append(("str", "".join(value), opened_on))
            i = j + 1
            continue
        if ch == "'":
            if text.startswith("\\", i + 1):
                close = text.find("'", i + 3)
                if close < 0:
                    raise Unreadable(line, "unterminated char literal")
                i = close + 1
            elif text.startswith("'", i + 2):
                i += 3
            else:
                i += 1  # a lifetime or a label; its name lexes as an identifier
            continue
        word = IDENT.match(text, i) or NUMBER.match(text, i)
        if word:
            kind = "id" if ch.isalpha() or ch == "_" else "num"
            tokens.append((kind, word.group(), line))
            i = word.end()
            continue
        tokens.append(("p", ch, line))
        i += 1
    return tokens


def is_tok(tokens, i, kind, value=None):
    return 0 <= i < len(tokens) and tokens[i][0] == kind and value in (None, tokens[i][1])


def opens(tokens, i):
    return is_tok(tokens, i, "p") and tokens[i][1] in CLOSERS


def close_of(tokens, i):
    """Index of the delimiter that closes the one at `i`."""
    expecting = []
    for j in range(i, len(tokens)):
        kind, value, line = tokens[j]
        if kind != "p":
            continue
        if value in CLOSERS:
            expecting.append(CLOSERS[value])
        elif value in CLOSERS.values():
            if not expecting or expecting.pop() != value:
                raise Unreadable(line, "unbalanced delimiter")
            if not expecting:
                return j
    raise Unreadable(tokens[i][2], "unclosed delimiter")


def split_commas(tokens):
    """`tokens` split at the commas that are not inside a delimiter."""
    parts, current, depth = [], [], 0
    for token in tokens:
        if token[0] == "p" and token[1] in CLOSERS:
            depth += 1
        elif token[0] == "p" and token[1] in CLOSERS.values():
            depth -= 1
        if token[:2] == ("p", ",") and depth == 0:
            parts.append(current)
            current = []
        else:
            current.append(token)
    if current:
        parts.append(current)
    return parts


def read_sites(tokens):
    """(label, line, token index, argument tokens) for each include macro and each #[path].

    The index is the macro's name or the attribute's `#`, so it sits where the read does in the
    file: inside the same macro bodies, test modules and blocks.
    """
    for i, (kind, value, line) in enumerate(tokens):
        if kind == "id" and value in INCLUDE_MACROS and is_tok(tokens, i + 1, "p", "!"):
            if opens(tokens, i + 2):
                yield value + "!", line, i, tokens[i + 3 : close_of(tokens, i + 2)]
        elif kind == "p" and value == "#":
            bracket = i + 2 if is_tok(tokens, i + 1, "p", "!") else i + 1
            name_at = bracket + 1
            if is_tok(tokens, name_at, "id", "r") and is_tok(tokens, name_at + 1, "p", "#"):
                name_at += 2  # a raw identifier, #[r#path]
            named = is_tok(tokens, name_at, "id") and tokens[name_at][1]
            if is_tok(tokens, bracket, "p", "[") and named in ("path", "cfg_attr"):
                for k in range(bracket + 1, close_of(tokens, bracket) - 2):
                    if (
                        is_tok(tokens, k, "id", "path")
                        and is_tok(tokens, k + 1, "p", "=")
                        and is_tok(tokens, k + 2, "str")
                    ):
                        yield "#[path]", tokens[k][2], i, [tokens[k + 2]]


def delimiter_depths(tokens):
    """For each token, how many delimiters are open around it. File level is 0."""
    depths, depth = [], 0
    for kind, value, _ in tokens:
        if kind == "p" and value in CLOSERS.values():
            depth -= 1
        depths.append(depth)
        if kind == "p" and value in CLOSERS:
            depth += 1
    return depths


def module_declarations(tokens):
    """(line, name) for each `mod name;`, a module read from a file; name None when a macro
    metavariable supplies it."""
    for i in range(len(tokens)):
        if not is_tok(tokens, i, "id", "mod"):
            continue
        j = i + 1
        if is_tok(tokens, j, "id", "r") and is_tok(tokens, j + 1, "p", "#"):
            j += 2  # a raw identifier, r#name
        if is_tok(tokens, j, "p", "$"):
            yield tokens[i][2], None
        elif is_tok(tokens, j, "id") and is_tok(tokens, j + 1, "p", ";"):
            yield tokens[i][2], tokens[j][1]


def renamed_macros(tokens, names):
    """(line, name) for each macro in `names` that a `use` declaration imports under another name.

    Only the tokens of a `use` up to its `;` are searched, so a variable named `include` followed
    by an `as` cast elsewhere is not taken for an import.
    """
    for i in range(len(tokens)):
        if not is_tok(tokens, i, "id", "use"):
            continue
        j = i + 1
        while j < len(tokens) and not is_tok(tokens, j, "p", ";"):
            if tokens[j][0] == "id" and tokens[j][1] in names and is_tok(tokens, j + 1, "id", "as"):
                yield tokens[j][2], tokens[j][1]
            j += 1


def path_pieces(args, in_macro):
    """A path argument as a list of literal text, ROOTED, and ("var", name) for a metavariable."""
    if args and args[-1][:2] == ("p", ","):
        args = args[:-1]
    if len(args) == 1 and args[0][0] == "str":
        return [args[0][1]]
    if in_macro and len(args) == 2 and args[0][:2] == ("p", "$") and args[1][0] == "id":
        return [("var", args[1][1])]
    if (
        len(args) >= 4
        and is_tok(args, 0, "id")
        and is_tok(args, 1, "p", "!")
        and opens(args, 2)
        and close_of(args, 2) == len(args) - 1
    ):
        inner = split_commas(args[3:-1])
        if args[0][1] == "concat":
            return [piece for part in inner for piece in path_pieces(part, in_macro)]
        if args[0][1] == "env" and inner and len(inner[0]) == 1 and inner[0][0][0] == "str":
            if inner[0][0][1] == "CARGO_MANIFEST_DIR":
                return [ROOTED]
            raise Refused(f'env!("{inner[0][0][1]}") is not a location this check knows')
    raise Refused('it is not a string literal, concat! or env!("CARGO_MANIFEST_DIR")')


def place(includer, pieces):
    """Where a read lands: (the path as written, its package-relative form or None).

    None means the path leaves the package at some step, wherever it ends up. `#[path]` and the
    include macros share this one function, so the two cannot come to disagree about what
    "inside the package" means.

    A `..` after a directory the path names is refused unless the path leaves anyway: it holds
    only if that directory is in the tarball, and cargo packages files, not directories. A
    leading `..` climbs out of the includer's own directory, which holds the includer.
    """
    rooted = bool(pieces) and pieces[0] is ROOTED
    if any(piece is ROOTED for piece in pieces[1:]):
        raise Refused('env!("CARGO_MANIFEST_DIR") is not at the start of the path')
    text = "".join(pieces[1:] if rooted else pieces)
    written = ROOTED_AS_WRITTEN + text if rooted else text
    if "\\" in text:
        raise Refused("it contains a backslash")
    if rooted:
        if text and not text.startswith("/"):
            return written, None  # `<root>-data/x` names a sibling of the package directory
        steps = []
    else:
        if text.startswith("/"):
            return written, None
        steps = includer.split("/")[:-1]
    named = climbed_from = None
    for step in text.split("/"):
        if step in ("", "."):
            continue
        if step != "..":
            steps.append(step)
            named = step
            continue
        if named is not None and climbed_from is None:
            climbed_from = named
        if not steps:
            return written, None
        steps.pop()
    if climbed_from is not None:
        raise Refused(
            f'".." follows the directory name "{climbed_from}", and cargo packages files, '
            "not directories"
        )
    return written, "/".join(steps)


def macro_bodies(tokens):
    """(name, index of the opening delimiter, index of its close) for each macro_rules! here."""
    for i in range(len(tokens)):
        if not (is_tok(tokens, i, "id", "macro_rules") and is_tok(tokens, i + 1, "p", "!")):
            continue
        j = i + 2
        if is_tok(tokens, j, "id", "r") and is_tok(tokens, j + 1, "p", "#"):
            j += 2  # a raw identifier, macro_rules! r#name
        if is_tok(tokens, j, "id") and opens(tokens, j + 1):
            yield tokens[j][1], j + 1, close_of(tokens, j + 1)


def single_literal_parameter(tokens, opening, closing):
    """The metavariable of a macro written as one rule `($name:literal) => { ... }`, else None."""
    head = [token[:2] for token in tokens[opening + 1 : opening + 9]]
    before, after = [("p", "("), ("p", "$")], [("p", ":"), ("id", "literal")] + ARROW
    if len(head) != 8 or head[:2] != before or head[3:] != after or head[2][0] != "id":
        return None
    if not opens(tokens, opening + 9):
        return None
    after = close_of(tokens, opening + 9) + 1
    if is_tok(tokens, after, "p", ";"):
        after += 1
    return head[2][1] if after == closing else None


def test_only_ranges(tokens):
    """Token ranges compiled only under test: a `#![cfg(test)]` file, a `#[cfg(test)] mod x { }`."""
    shapes = [token[:2] for token in tokens]
    ranges = []
    # Only leading inner attributes can gate the file.
    next_inner = 0
    for i, shape in enumerate(shapes):
        if shape != ("p", "#"):
            continue
        if i == next_inner and shapes[i + 1 : i + 3] == [("p", "!"), ("p", "[")]:
            next_inner = close_of(tokens, i + 2) + 1
            if shapes[i + 2 : next_inner] == CFG_TEST:
                ranges.append((0, len(tokens)))
        elif shapes[i + 1 : i + 7] == CFG_TEST:
            j = i + 7
            while is_tok(tokens, j, "p", "#") and is_tok(tokens, j + 1, "p", "["):
                j = close_of(tokens, j + 1) + 1
            if is_tok(tokens, j, "id", "pub"):
                j = close_of(tokens, j + 1) + 1 if is_tok(tokens, j + 1, "p", "(") else j + 1
            if is_tok(tokens, j, "id", "mod") and is_tok(tokens, j + 2, "p", "{"):
                ranges.append((j + 2, close_of(tokens, j + 2)))
    return ranges


# Cargo accepts indentation and both TOML quoting styles for package keys.
INCLUDE_KEY = r"""(?m)^[ \t]*(?:include|"include"|'include')\s*"""
EXCLUDE_KEY = r"""(?m)^[ \t]*(?:exclude|"exclude"|'exclude')\s*"""
EXCLUDE_LIST = re.compile(EXCLUDE_KEY + r"=\s*\[")


def manifest_exclude(text):
    """The entries of `exclude`, with what its comments say left out."""
    opening = EXCLUDE_LIST.search(text)
    entries = []
    for line in text[opening.end() :].splitlines() if opening else []:
        code = re.sub(r'("[^"]*")|#.*', lambda found: found.group(1) or "", line)
        entries.extend(re.findall(r'"([^"]*)"', code))
        if "]" in re.sub(r'"[^"]*"', "", code):
            break
    return entries


def packaging_key_problems(text):
    """What this check cannot read in how the manifest picks the package's files.

    It reads one form: `exclude = [ ... ]` holding double-quoted strings. cargo also takes
    `include`, an inherited `exclude.workspace`, and single-quoted TOML strings; each is refused
    rather than modelled.
    """
    problems = []
    if re.search(INCLUDE_KEY + r"[.=]", text):
        problems.append("`include` is set, and this check reads only `exclude`")
    if re.search(EXCLUDE_KEY + r"(\.|=\s*[^\[\s])", text):
        problems.append(
            "`exclude` is not written as a list of strings, which is the only form this check reads"
        )
    opening = EXCLUDE_LIST.search(text)
    for line in text[opening.end() :].splitlines() if opening else []:
        code = re.sub(r'("[^"]*")|#.*', lambda found: found.group(1) or "", line)
        rest = re.sub(r'"[^"]*"', "", code)
        if rest.split("]", 1)[0].strip(" \t,"):
            problems.append(
                "an `exclude` entry is not a double-quoted string, which is the only form this "
                "check reads"
            )
            break
        if "]" in rest:
            break
    return problems


def names_one_packaged_file(entry):
    """True for the plain path of a file here, which is the only `exclude` entry this check reads.

    cargo matches `exclude` as gitignore patterns. A pattern can hold more files than this check
    would know about, so one is refused rather than guessed at.
    """
    steps = entry.split("/")
    return (
        len(steps) > 1
        and all(step not in ("", ".", "..") for step in steps)
        and not re.search(r"[*?\[\]!\\]", entry)
        and (CLI_DIR / entry).is_file()
    )


findings = []

findings.extend(f"Cargo.toml: {problem}" for problem in packaging_key_problems(cli_text))
for nested in sorted(CLI_DIR.rglob("Cargo.toml")):
    nested_rel = nested.relative_to(CLI_DIR).as_posix()
    if nested_rel != "Cargo.toml":
        findings.append(
            f"{nested_rel}: a nested Cargo.toml makes cargo leave its directory out of the "
            "package, which this check does not model"
        )

exclude_entries = manifest_exclude(cli_text)
excluded = set(exclude_entries)
for entry in exclude_entries:
    if not names_one_packaged_file(entry):
        findings.append(
            f'Cargo.toml: exclude entry "{entry}" is not the path of one file in the package'
        )
    elif entry.endswith(".rs") and not TEST_TARGET.fullmatch(entry):
        # The one .rs file no module of this crate can name without a `mod x;` the loop below
        # sees: a test target directly under tests/. Anything else might be a module's file.
        findings.append(
            f'Cargo.toml: exclude entry "{entry}" is a .rs file other than a test target '
            "directly under tests/, so a module may still name it"
        )

sources = {}
for src in sorted(CLI_DIR.rglob("*.rs")):
    rel = src.relative_to(CLI_DIR).as_posix()
    if rel in excluded:
        continue
    try:
        sources[rel] = lex(src.read_text(encoding="utf-8"))
    except Unreadable as why:
        findings.append(f"{rel}:{why.line}: cannot be read as Rust: {why.reason}")


def macro_calls(name):
    """(file, line, argument tokens) for each `name!(...)` in a packaged source."""
    for rel, tokens in sources.items():
        for i in range(len(tokens)):
            called = is_tok(tokens, i, "id", name) and is_tok(tokens, i + 1, "p", "!")
            if called and opens(tokens, i + 2):
                args = tokens[i + 3 : close_of(tokens, i + 2)]
                if args and args[-1][:2] == ("p", ","):
                    args = args[:-1]
                yield rel, tokens[i][2], args


def expansions(rel, tokens, line, index, args, macros):
    """What one read site stands for: (file, line, pieces or a Refused), itself or once per call.

    rustc resolves a relative include against the file that invokes the outermost macro, not the
    file that defines it, so only a path rooted at the package root can be placed from here.
    """
    enclosing = [macro for macro in macros if macro[1] < index < macro[2]]
    pieces = path_pieces(args, in_macro=bool(enclosing))
    if not enclosing:
        return [(rel, line, pieces)]
    if not pieces or pieces[0] is not ROOTED:
        raise Refused(
            "inside macro_rules! a relative path is read from the file that invokes the macro; "
            'root it at env!("CARGO_MANIFEST_DIR")'
        )
    variables = {piece[1] for piece in pieces if isinstance(piece, tuple)}
    if not variables:
        return [(rel, line, pieces)]
    name, opening, closing = enclosing[-1]
    if variables != {single_literal_parameter(tokens, opening, closing)}:
        raise Refused(f"macro {name} is not a single rule taking one literal")
    calls = list(macro_calls(name))
    if not calls:
        raise Refused(f"macro {name} is never invoked, so its path has no value to check")
    out = []
    for call_rel, call_line, call_args in calls:
        if len(call_args) == 1 and call_args[0][0] == "str":
            value = [call_args[0][1] if isinstance(piece, tuple) else piece for piece in pieces]
        else:
            value = Refused(f"macro {name} is invoked with something other than one string literal")
        out.append((call_rel, call_line, value))
    return out


# The macros whose calls this check finds by name: the include macros, and each macro_rules! of
# this crate whose body reads a file. A `use` that renames one hides its calls, so it is refused.
READ_BY_NAME = set(INCLUDE_MACROS)
for tokens in sources.values():
    try:
        sites = [index for _, _, index, _ in read_sites(tokens)]
        for name, opening, closing in macro_bodies(tokens):
            if any(opening < index < closing for index in sites):
                READ_BY_NAME.add(name)
    except Unreadable:
        pass  # reported, with its line, by the loop below

# Each read as (file, line, label, path as written, package-relative target or None, test-only).
reads = []
for rel, tokens in sources.items():
    try:
        macros = list(macro_bodies(tokens))
        depths = delimiter_depths(tokens)
        test_only = test_only_ranges(tokens)
        for line, name in module_declarations(tokens):
            if name is None:
                findings.append(
                    f"{rel}:{line}: a macro declares a module by metavariable, so this check "
                    "cannot tell which file it reads"
                )
            elif f"tests/{name}.rs" in excluded:
                findings.append(
                    f"{rel}:{line}: mod {name}; may name tests/{name}.rs, which `exclude` keeps "
                    "out of the package"
                )
        for line, name in renamed_macros(tokens, READ_BY_NAME):
            findings.append(
                f"{rel}:{line}: a use imports {name} under another name, so this check cannot "
                "tell where it is invoked"
            )
        for label, line, index, args in read_sites(tokens):
            try:
                if label == "#[path]" and depths[index]:
                    raise Refused(
                        "it is not at file level; inside a block rustc resolves it from the "
                        "enclosing modules, which this check does not model"
                    )
                expanded = expansions(rel, tokens, line, index, args, macros)
            except Refused as why:
                expanded = [(rel, line, why)]
            # A read that reaches us through a macro call is never counted as test-only: the
            # call may sit anywhere, and only a read known to be test-only may be recorded.
            direct = len(expanded) == 1 and expanded[0][:2] == (rel, line)
            in_test = direct and any(low <= index <= high for low, high in test_only)
            for at_rel, at_line, pieces in expanded:
                try:
                    if isinstance(pieces, Refused):
                        raise pieces
                    written, target = place(rel, pieces)
                except Refused as why:
                    findings.append(f"{at_rel}:{at_line}: {label} path cannot be placed: {why}")
                    continue
                reads.append((at_rel, at_line, label, written, target, in_test))
    except Unreadable as why:
        findings.append(f"{rel}:{why.line}: cannot be read as Rust: {why.reason}")

# A unit test under src/ that reads outside the package cannot be kept out with `exclude`: the
# binary is built from that file. Such a read is a defect in the published crate either way, so
# it is refused unless it is recorded, by file and by path, in KNOWN_ESCAPES -- and the record is
# held to what it says. It may name only src/, only test-only code, and only a read that exists,
# so a new file and path pair cannot join quietly, a line cannot cover a read that would break
# `cargo publish`, and a line cannot outlive the read it names. A line covers every test-only
# read of its pair; repeated reads within a recorded pair are not counted.
recorded = set()
known_path = ROOT / KNOWN_ESCAPES
for number, raw in enumerate(
    known_path.read_text(encoding="utf-8").splitlines() if known_path.is_file() else [], 1
):
    fields = raw.split()
    if not fields or fields[0].startswith("#"):
        continue
    if len(fields) != 2:
        findings.append(f'known escapes line {number}: expected "<file> <path>"')
        continue
    file, path = fields
    matching = [
        i
        for i, read in enumerate(reads)
        if read[0] == file and read[3] == path and read[4] is None
    ]
    if not file.startswith("src/"):
        findings.append(
            f"known escapes line {number}: {file} is not under src/; a test target is kept out "
            "with exclude"
        )
    elif not matching:
        findings.append(
            f'known escapes line {number}: {file} "{path}" matches no read that leaves the package'
        )
    elif not all(reads[i][5] for i in matching):
        findings.append(
            f'known escapes line {number}: {file} "{path}" is not inside #[cfg(test)], so it '
            "cannot be recorded"
        )
    else:
        recorded.update(matching)

for i, (rel, line, label, written, target, _) in enumerate(reads):
    if target is None:
        if i not in recorded:
            findings.append(f'{rel}:{line}: {label} reads "{written}", which leaves the package')
    elif target in excluded:
        findings.append(
            f'{rel}:{line}: {label} reads "{written}", which `exclude` keeps out of the package '
            f"({target})"
        )
    elif not (CLI_DIR / target).is_file():
        findings.append(
            f'{rel}:{line}: {label} reads "{written}", which is not a file in the package '
            f"({target})"
        )
    elif label in COMPILED and not target.endswith(".rs"):
        findings.append(
            f'{rel}:{line}: {label} reads "{written}", which compiles as Rust but is not a .rs '
            f"file this check reads ({target})"
        )

if findings:
    print()
    print("Publish-shape guardrail FAILED.")
    print()
    print("A packaged assay-cli source reads a file at compile time that the published crate")
    print("will not hold. cargo package copies only this package's files, so `cargo test` on the")
    print("crates.io source fails with \"couldn't read ...\". cargo publish itself still succeeds,")
    print("because it builds the binary and never the tests, which is exactly why this has to be")
    print("caught here.")
    print()
    for finding in findings:
        print(f"  - {finding}")
    print()
    print("A test under tests/: add it to `exclude` in crates/assay-cli/Cargo.toml with a comment")
    print("that says what it reads, or move what it reads inside the package.")
    print("Code under src/: `exclude` cannot help, the binary is built from it. Move what it reads")
    print("inside the package. Outside #[cfg(test)] such a read breaks cargo publish itself.")
    print("A path that cannot be placed: write it as a string literal, or as")
    print('concat!(env!("CARGO_MANIFEST_DIR"), "/...").')
    print(f"{KNOWN_ESCAPES} records unit-test reads under src/ that are known")
    print("and not fixed. It is a list of open defects, not a way to pass this check.")
    sys.exit(1)

print("Publish-shape guardrail OK: every file a packaged source reads at compile time is packaged")
print(
    f"({len(sources)} source file(s), {len(reads)} read(s) placed, "
    f"{len(excluded)} excluded path(s) honoured)."
)
if recorded:
    print()
    print(f"KNOWN, NOT FIXED: {len(recorded)} unit-test read(s) under src/ leave the package")
    print(f"(recorded in {KNOWN_ESCAPES}).")
    print("`cargo test` on the published crate cannot compile the unit-test target until they")
    print("are gone.")
    for i in sorted(recorded):
        print(f"    {reads[i][0]}:{reads[i][1]} reads {reads[i][3]}")
PY
