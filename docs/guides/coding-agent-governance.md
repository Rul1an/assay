# Coding-Agent Governance: run the agent under a policy

Coding agents (Claude Code, Cursor, Codex, and cloud-autonomous runners) run shell,
edit files, and reach the network with broad blast radius. Their editor-native
permission prompts are self-reported and editor-specific. `assay sandbox` runs the agent
under a policy that does not depend on the editor, enforced where Landlock is available. It
records which program it started, which environment variable names that program received, and
whether containment was weakened.

**It does not record what the agent does after that.** It does not see which files the agent
reads or writes, which other programs it starts, or which connections it makes. Landlock
restricts access; it does not report it. An empty list in the output means that nobody looked.

If your agent uses an MCP server, you can also control which tool calls reach it.
[Try allowing a directory listing](https://getassay.dev/playground/?example=list-folder),
then select a file write under the same policy. The playground shows precomputed
MCP decisions, separate from the sandbox restrictions below.

## What you get

Run any command (including a coding-agent CLI) under the sandbox with profiling on:

```bash
assay sandbox \
  --profile run.profile.yaml \
  --profile-report run.report.md \
  -- <your coding-agent command> [args...]
```

This produces three artifacts:

- `run.profile.yaml`: a starting point for a policy. No file access is recorded, so its
  `fs.allow` list is empty. Add the paths that the agent needs yourself.
- `run.profile.evidence.yaml`: an **evidence profile** with the program that was started and any
  containment degradations, under a run id of the form `sandbox_<sha256-prefix>`.
- `run.report.md` — a human-readable summary (the path passed to `--profile-report`;
  if that flag is omitted it defaults to `run.profile.yaml.report.md`).

Use `--profile-format json` for JSON instead of YAML.

## Enforcement modes

The sandbox uses Landlock when available:

- default: containment is active when Landlock is present.
- `--dry-run`: run without blocking. It does not report which actions the policy would have
  blocked, because file access is not recorded: exit code 0 does not mean that the run stayed
  inside the policy.
- `--enforce`: require active enforcement. If the host has no Landlock backend, or
  the policy conflicts with Landlock's allow-only model, the run exits 2 and
  executes nothing. Pass `--allow-audit-fallback` to keep the old degrade-and-record
  behaviour. `--fail-closed` is unchanged and is implied by `--enforce`.

Pass a policy with `--policy assay.yaml`; without one, a minimal default applies.
Environment scrubbing is on by default (`--env-strict`, `--env-strip-exec`,
`--env-allow a,b`, `--env-safe-path` to tune; `--env-passthrough` is the unsafe
escape hatch).

## The three controls

The policy covers the three controls that matter most for an autonomous agent. None of them
gives a record of what the agent tried:

- **Network egress**: NET allow/deny rules.
- **File writes**: FS allow/deny rules.
- **Configuration protection**: deny rules over sensitive paths.

## Honest limits (read this)

- Landlock is a lightweight in-kernel containment layer. It is **not** VM-level
  isolation. For genuinely untrusted code, run the agent inside a microVM or gVisor
  and use Assay for the policy on top of that isolation.
- Assay does **not** prevent prompt injection. There is no deterministic prevention
  for prompt injection; the only provable defense is isolating the environment. The
  sandbox limits what an injected instruction can reach; it does not make it safe.
- The evidence profile is not a list of what the agent did, and not a proof of intent.

Most useful in CI and cloud-autonomous runs, where nobody is there to answer an
interactive permission prompt.

## Canonical evidence bundle

Add `--bundle <path>` (alongside `--profile`) to also emit a canonical evidence
bundle (`.tar.gz`, manifest + events) of the same record, consumable by
`assay evidence lint` / `diff`:

```bash
assay sandbox \
  --profile run.profile.yaml \
  --bundle run.bundle.tar.gz \
  -- <your coding-agent command> [args...]

assay evidence lint run.bundle.tar.gz
```

The bundle carries an event for the program that was started, one for each containment
degradation, a summary event and a coding-agent evidence pack, under the
deterministic profile run id (event timestamps reflect emission time). The summary
event names the program and holds a digest of its arguments, not the arguments. The pack says
per surface what was watched: `files`, `network` and `mcp_tools` are `absent`, which means that
nobody looked, and `commands` is `partial`, because only the started program is known. So the
bundle cannot support a claim that no file was changed. Bundles from Assay 4.0.0 to 9.1.0 say
`observed` for `files` and `commands`, or `partial` after a containment degradation. Nothing
watched files in those versions either: do not read an empty `files_changed` in them as "no file
was changed". The `declared_scope` of the pack does not hold your policy: `network` is always
`allowed`, also with `--enforce-net`. To record what was enforced for TCP connects, run with
`--enforce --enforce-net --enforcement-health <file>`, with a new file for each run: a run that falls
back to audit does not write it and leaves an older file in place. A matching
Assay-Harness recipe, gate, and report over this bundle is tracked next (see ADR-035
and ADR-051).

See also: [Editor MCP recipe](editor-mcp-recipe.md), [ADR-035](../architecture/ADR-035-sandbox-the-agent-evidence.md).
