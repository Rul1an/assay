# Sandbox Policies Reference

This page documents the policy shape consumed by `assay sandbox --policy`.
It does not describe the separate MCP policy format consumed by
`assay policy validate`.

## Current schema

```yaml
api_version: "assay/v1"

fs:
  allow:
    - "/opt/example-data"
  deny:
    - "${HOME}/.ssh"

net:
  allow: []
  deny: []
```

All entries under `fs` and `net` are strings. A named policy that is
missing or cannot be parsed is fatal: `assay sandbox` exits 2 with
`E_POLICY_LOAD_FAILED_UNENFORCEABLE` and does not start the child.

The maximum policy file size is 1,000,000 bytes, including comments.

`api_version` defaults to `assay/v1`. The current loader deserializes this
field but does not yet reject other values.

The schema also deserializes an `extends` list, but the sandbox runtime does
not resolve or merge those entries. A non-empty list is therefore a fatal
configuration error. `assay sandbox --profile` emits an empty list because
pack resolution is unsupported.

A policy file holds only these keys: `api_version`, `extends`, `fs` with
`allow` and `deny`, and `net` with `allow` and `deny`. Any other key, at the
root or inside `fs` or `net`, is refused before the child starts, with
`E_POLICY_LOAD_FAILED_UNENFORCEABLE` and every such key named, because an
ignored key would leave the policy weaker than the file reads. That includes
a misspelled key, a key with no value, and the `env`, `processes` and `meta`
blocks that `assay sandbox --profile` wrote into its suggestion up to 6.23.0,
which the loader never read; delete those blocks to load such a file.
Deleting them changes nothing the sandbox enforces and restores nothing they
described: a sandbox policy has no list of allowed programs, and it does not
control environment variables. It restricts filesystem access through `fs`
(Landlock, Linux) and TCP destination ports through `net.allow` under
`--enforce --enforce-net`; environment variables are controlled with
`--env-allow` and `--env-strict` (see [assay sandbox](cli/sandbox.md)).
An MCP `policy.yaml` is a different format and is refused here too.

## Filesystem contract

On Linux with Landlock available, the runtime installs these baseline rules:

- the working directory is readable and executable;
- the scoped Assay temporary directory has full filesystem access;
- required system files are readable;
- required runtime directories are readable and executable.

Each entry in `fs.allow` names an existing file or directory and grants the
Landlock access set used for explicit policy allows. For a directory, Landlock
applies the rule beneath that directory. The current policy shape cannot
express separate read, write, or execute permissions for a custom allow.

Use exact paths:

```yaml
fs:
  allow:
    - "${CWD}/data"
    - "/opt/example-cache"
```

Do not append shell-style glob syntax such as `/**`. The runtime passes the
expanded string to the filesystem and does not implement policy globs. A
nonexistent path does not become an active Landlock rule.

`fs.deny` is used for compatibility checking. Landlock is allowlist-based:
paths not admitted by the baseline or an explicit allow are unavailable.
A deny nested inside an allowed directory cannot be represented. Assay
therefore degrades to audit mode when `--enforce` is not set, exits 2 with
`--fail-closed` or `--enforce`, or continues in audit with
`--enforce --allow-audit-fallback`, rather than claiming that the nested deny
was enforced.

```yaml
# Not enforceable: the allow grants the whole directory while the deny is nested in it.
fs:
  allow:
    - "${HOME}"
  deny:
    - "${HOME}/.ssh"
```

## Path expansion

The filesystem enforcement path expands:

| Token | Meaning |
|---|---|
| `~` at the start of a path | current home directory |
| `${HOME}` | current home directory |
| `${CWD}` | process current directory |
| `${USER}` | current username |

`${TMPDIR}` is not expanded. The scoped Assay temporary directory is already
part of the baseline Landlock rules and should not be added through a literal
`${TMPDIR}` policy entry.

`${CWD}` and relative policy paths resolve against Assay's launch directory,
including when `--workdir` selects a different child directory. Relative
`--workdir` values also resolve against that launch directory. The implicit
read/execute grant follows the selected child directory; the launch directory
is not additionally granted unless a policy entry allows it.

Preflight and Landlock use the same filesystem grant plan, including the
baseline system files and runtime directories. A deny overlapping any grant
in either direction is unenforceable and follows the existing refusal or
explicit audit-fallback rules. Existing symlinks are resolved before comparing
paths; missing deny descendants are checked against their resolved ancestors.
Unresolvable filesystem paths, including dangling deny symlinks and unreadable
allow paths, follow the same refusal or
audit-fallback rules. This
pathname check does not protect against concurrent changes by other host
processes or discover hard-link and bind-mount aliases.

## Network contract

Network policy has no enforcement effect unless both `--enforce` and
`--enforce-net` are supplied and the host supports Landlock network rules.

The enforced form is an allowlist of explicit TCP destination ports:

```yaml
net:
  allow:
    - "443"
    - "tcp:8443"
  deny: []
```

The following forms are rejected by `--enforce-net`:

- hostnames, IP addresses, CIDRs, and wildcards;
- UDP, QUIC, or other non-TCP protocols;
- port ranges and port 0;
- every `net.deny` entry.

Landlock can constrain TCP destination ports, not endpoint identity. Without
`--enforce-net`, `net.allow` and `net.deny` are retained policy data but are not
kernel network enforcement.

## Examples

### Baseline filesystem containment

No explicit filesystem allow is required to read and execute from the working
directory or to use Assay's scoped temporary directory:

```yaml
api_version: "assay/v1"

fs:
  allow: []
  deny:
    - "${HOME}/.ssh"

net:
  allow: []
  deny: []
```

### Writable data directory

An explicit allow grants the current full-access policy permission set beneath
that directory:

```yaml
api_version: "assay/v1"

fs:
  allow:
    - "${CWD}/output"
  deny: []

net:
  allow: []
  deny: []
```

### Enforced HTTPS destination port

Use this with `--enforce --enforce-net` on a compatible Linux host:

```yaml
api_version: "assay/v1"

fs:
  allow: []
  deny: []

net:
  allow:
    - "443"
  deny: []
```

## Checking a sandbox policy

There is not yet a dedicated validation command for this sandbox schema.
`assay policy validate` validates the separate MCP policy format.

To exercise sandbox loading with a harmless command:

```bash
assay sandbox --policy my-policy.yaml -- true
```

This confirms that the file parses and passes the runtime's compatibility
checks. On a supported Linux host it also applies the resulting containment
before starting `true`.

Exit code 2 covers configuration that cannot be enforced, including:

- a missing or malformed named policy, including one with a key the loader
  does not read;
- a missing containment backend under `--enforce`;
- a Landlock compatibility conflict under `--fail-closed` or `--enforce` without `--allow-audit-fallback`.

A network policy that `--enforce-net` cannot enforce exits 4, and the command does not start.

## Current limitations

- non-empty `extends` is rejected because pack resolution is not implemented;
- Custom filesystem allows do not carry per-operation permissions.
- Policy globs such as `/**` are not implemented.
- `${TMPDIR}` is not expanded.
- `${CWD}` does not follow a different `--workdir`.
- Network enforcement accepts explicit TCP ports only.
- A host without the required Landlock support cannot provide the Linux
  enforcement described here.
