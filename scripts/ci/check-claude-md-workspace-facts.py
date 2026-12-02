#!/usr/bin/env python3
"""CLAUDE.md's workspace facts must be the ones the workspace states.

Every agent session loads CLAUDE.md, and its opening sentence gives the workspace version, the
member count, how many members live under `crates/`, the one member outside it, and how many are
`publish = false`. Its CI section gives the crates.io publish order. Each was written once by hand
and re-derived by nothing: the version said 6.3.0 through the 7.x and 8.x releases, the counts
still included two crates that ADR-052 removed from the workspace, and the publish order named 9
of the 15 crates `publish_idempotent.sh` publishes. `conformance/UNGUARDED-CLAIMS.md` recorded
the last two as unguarded and recommended this check.

The sources are the ones that decide those facts. The root `Cargo.toml` gives the version
(`[workspace.package].version`) and the member list; each member's own manifest gives its
`publish` value; the `CRATES` array in `scripts/ci/publish_idempotent.sh` is the order the release
workflow publishes in and validates against the dependency graph before the first upload.

A member list that is not a list of literal paths cannot be counted without Cargo's glob rules,
so it is refused rather than approximated. So is a CLAUDE.md that no longer carries the sentence:
rewording it is a reason to update this check, not a pass.

`--self-test` applies named mutants to a scratch copy of the inputs and requires each to fail with
the rule that names it. The check always reads the checkout this file sits in. It takes no path
argument, so nothing a caller passes can choose which files it opens.
"""

from __future__ import annotations

import argparse
import re
import shutil
import sys
import tempfile
import tomllib
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
CLAUDE = Path("CLAUDE.md")
CARGO = Path("Cargo.toml")
PUBLISH_SCRIPT = Path("scripts/ci/publish_idempotent.sh")

SENTENCE = re.compile(
    r"Rust monorepo, workspace version `(?P<version>[^`]+)`,\s+(?P<members>\d+) workspace packages"
    r"\s+\((?P<crates>\d+) under `crates/` plus\s+`(?P<outside>[^`]+)`;\s+"
    r"(?P<unpublished>\d+) are `publish = false`\)"
)
PUBLISH_ORDER = re.compile(
    r"^- `scripts/ci/publish_idempotent\.sh`: Publish order: (?P<chain>.+)$", re.MULTILINE
)
GLOB = re.compile(r"[*?\[\]{}]")


class Underivable(Exception):
    """A source cannot be read as the facts this check compares."""


class GlobMembers(Underivable):
    """The member list uses a glob, which only Cargo's own rules can expand."""


def _publishable(package: dict, workspace_package: dict, where: str) -> bool:
    publish = package.get("publish", True)
    if isinstance(publish, dict):
        if publish != {"workspace": True}:
            raise Underivable(f"{where}: publish table must be {{ workspace = true }}")
        publish = workspace_package.get("publish", True)
    if publish is True:
        return True
    if publish is False or publish == []:
        return False
    if isinstance(publish, list) and all(isinstance(r, str) for r in publish):
        return True
    raise Underivable(f"{where}: unrecognised publish value {publish!r}")


def publish_order(root: Path) -> list[str]:
    lines = (root / PUBLISH_SCRIPT).read_text(encoding="utf-8").splitlines()
    starts = [i for i, line in enumerate(lines) if line == "CRATES=("]
    if len(starts) != 1:
        raise Underivable(f"{PUBLISH_SCRIPT}: expected exactly one 'CRATES=(' line")
    order = []
    for line in lines[starts[0] + 1:]:
        stripped = line.strip()
        if stripped == ")":
            return order
        if not stripped or stripped.startswith("#"):
            continue
        match = re.fullmatch(r'"([a-z0-9][a-z0-9-]*)"', stripped)
        if match is None:
            raise Underivable(f"{PUBLISH_SCRIPT}: CRATES holds a non-literal entry {stripped!r}")
        order.append(match.group(1))
    raise Underivable(f"{PUBLISH_SCRIPT}: CRATES array is not closed")


def derive(root: Path) -> dict:
    manifest = tomllib.loads((root / CARGO).read_text(encoding="utf-8"))
    workspace = manifest.get("workspace")
    if not isinstance(workspace, dict):
        raise Underivable("Cargo.toml has no [workspace] table")
    workspace_package = workspace.get("package", {})
    version = workspace_package.get("version")
    if not isinstance(version, str):
        raise Underivable("Cargo.toml has no [workspace.package] version")
    members = workspace.get("members")
    if not isinstance(members, list) or not all(isinstance(m, str) for m in members):
        raise Underivable("Cargo.toml [workspace] members must be a list of paths")
    globbed = [m for m in members if GLOB.search(m)]
    if globbed:
        raise GlobMembers(f"Cargo.toml members use globs, which this check does not expand: {globbed}")
    unpublished = 0
    for member in members:
        package = tomllib.loads((root / member / "Cargo.toml").read_text(encoding="utf-8"))
        if not isinstance(package.get("package"), dict):
            raise Underivable(f"{member}/Cargo.toml has no [package] table")
        if not _publishable(package["package"], workspace_package, f"{member}/Cargo.toml"):
            unpublished += 1
    outside = sorted(m for m in members if not m.startswith("crates/"))
    return {
        "version": version,
        "members": len(members),
        "crates": len(members) - len(outside),
        "outside": outside,
        "unpublished": unpublished,
        "publish_order": publish_order(root),
    }


def problems(root: Path) -> list[tuple[str, str]]:
    try:
        facts = derive(root)
    except GlobMembers as error:
        return [("members-glob", str(error))]
    except (OSError, tomllib.TOMLDecodeError, Underivable) as error:
        return [("derive", str(error))]
    text = (root / CLAUDE).read_text(encoding="utf-8")
    found = []
    sentences = list(SENTENCE.finditer(text))
    if len(sentences) != 1:
        found.append(("sentence", f"CLAUDE.md must carry the workspace sentence exactly once, found {len(sentences)}"))
    else:
        claim = sentences[0]
        checks = (
            ("version", claim["version"], facts["version"]),
            ("members", int(claim["members"]), facts["members"]),
            ("crates", int(claim["crates"]), facts["crates"]),
            ("outside", [claim["outside"]], facts["outside"]),
            ("unpublished", int(claim["unpublished"]), facts["unpublished"]),
        )
        for rule, claimed, actual in checks:
            if claimed != actual:
                found.append((rule, f"CLAUDE.md says {claimed!r}; the workspace says {actual!r}"))
    orders = list(PUBLISH_ORDER.finditer(text))
    if len(orders) != 1:
        found.append(("publish-order", f"CLAUDE.md must state the publish order exactly once, found {len(orders)}"))
    else:
        claimed = [name.strip() for name in orders[0]["chain"].split("->")]
        if claimed != facts["publish_order"]:
            found.append(("publish-order", f"CLAUDE.md says {claimed}; {PUBLISH_SCRIPT} CRATES is {facts['publish_order']}"))
    return found


def _copy_inputs(source: Path, target: Path) -> None:
    manifest = tomllib.loads((source / CARGO).read_text(encoding="utf-8"))
    members = list(manifest["workspace"]["members"])
    for relative in [CLAUDE, CARGO, PUBLISH_SCRIPT] + [Path(m) / "Cargo.toml" for m in members]:
        destination = target / relative
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source / relative, destination)
    # A member the mutants can add without depending on any directory outside the workspace.
    synthetic = target / "crates/assay-synthetic-member/Cargo.toml"
    synthetic.parent.mkdir(parents=True)
    synthetic.write_text('[package]\nname = "assay-synthetic-member"\npublish = false\n', encoding="utf-8")


def _replace(path: Path, old: str, new: str) -> None:
    text = path.read_text(encoding="utf-8")
    if old not in text:
        raise SystemExit(f"self-test mutant could not find {old!r} in {path}")
    path.write_text(text.replace(old, new, 1), encoding="utf-8")


def self_test() -> int:
    base = problems(REPO)
    if base:
        for rule, message in base:
            print(f"FAIL [{rule}] {message}", file=sys.stderr)
        print("self-test needs a clean tree; mutants not run", file=sys.stderr)
        return 1
    facts = derive(REPO)
    sentence = SENTENCE.search((REPO / CLAUDE).read_text(encoding="utf-8"))
    version, members = sentence["version"], sentence["members"]
    order = facts["publish_order"]
    mutants = {
        "claude-version-stale": ({"version"}, lambda r: _replace(r / CLAUDE, f"workspace version `{version}`", "workspace version `6.3.0`")),
        "claude-member-count": ({"members"}, lambda r: _replace(r / CLAUDE, f", {members} workspace packages", ", 22 workspace packages")),
        "claude-crates-count": ({"crates"}, lambda r: _replace(r / CLAUDE, f"({sentence['crates']} under", "(21 under")),
        "claude-unpublished-count": ({"unpublished"}, lambda r: _replace(r / CLAUDE, f"{sentence['unpublished']} are `publish = false`", "7 are `publish = false`")),
        "claude-outside-member": ({"outside"}, lambda r: _replace(r / CLAUDE, f"`{sentence['outside']}`;", "`python-sdk`;")),
        "claude-sentence-reworded": ({"sentence"}, lambda r: _replace(r / CLAUDE, "Rust monorepo, workspace version", "Rust monorepo at version")),
        "claude-publish-order-stale": ({"publish-order"}, lambda r: _replace(r / CLAUDE, " -> ".join(order), " -> ".join(order[:1] + order[2:]))),
        "claude-publish-order-missing": ({"publish-order"}, lambda r: _replace(r / CLAUDE, "`: Publish order: ", "`: publishes ")),
        "cargo-version-bump": ({"version"}, lambda r: _replace(r / CARGO, f'[workspace.package]\nversion = "{facts["version"]}"', '[workspace.package]\nversion = "99.0.0"')),
        "cargo-member-added": ({"members", "crates", "unpublished"}, lambda r: _replace(r / CARGO, '"crates/assay-adapter-api",', '"crates/assay-adapter-api",\n  "crates/assay-synthetic-member",')),
        "cargo-publish-flipped": ({"unpublished"}, lambda r: _replace(r / "crates/assay-xtask/Cargo.toml", "publish = false", "publish = true")),
        "cargo-member-glob": ({"members-glob"}, lambda r: _replace(r / CARGO, '"crates/assay-adapter-api",', '"crates/assay-adapter-*",')),
        "script-order-changed": ({"publish-order"}, lambda r: _replace(r / PUBLISH_SCRIPT, f'  "{order[0]}"\n  "{order[1]}"\n', f'  "{order[1]}"\n  "{order[0]}"\n')),
    }
    failures = 0
    for name, (expected, mutate) in mutants.items():
        with tempfile.TemporaryDirectory(prefix="claude-md-facts-") as scratch:
            root = Path(scratch)
            _copy_inputs(REPO, root)
            mutate(root)
            fired = {rule for rule, _ in problems(root)}
        missing = expected - fired
        if missing:
            failures += 1
            print(f"FAIL mutant {name} was not attributed to {sorted(missing)} (fired: {sorted(fired)})", file=sys.stderr)
        else:
            print(f"ok    {name} -> {','.join(sorted(fired))}")
    if failures:
        print(f"claude-md workspace facts self-test: {failures} mutants survived", file=sys.stderr)
        return 1
    print(f"claude-md workspace facts self-test passed ({len(mutants)} mutants caught)")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    found = problems(REPO)
    for rule, message in found:
        print(f"FAIL [{rule}] {message}", file=sys.stderr)
    if found:
        return 1
    facts = derive(REPO)
    print(
        "claude-md workspace facts match: "
        f"version {facts['version']}, {facts['members']} members ({facts['crates']} under crates/), "
        f"{facts['unpublished']} publish = false, publish order of {len(facts['publish_order'])} crates"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
