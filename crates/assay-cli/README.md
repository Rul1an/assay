# assay-cli

The `assay` CLI: check MCP tool calls against a policy and review the
decisions offline. Evidence bundles verify offline, and Linux kernel
enforcement is optional.

This page is the crate README selected by the `assay-cli` package
manifest. It is not a rendering of the workspace README. crates.io
already selects the crate version, so install commands here stay
unpinned.

Assay ships no single safety score; read each artifact’s source, coverage and non-claims before relying on it.

A deny is fail-closed caution, not a verdict on intent; an allow is the decision to forward, never proof the action happened.

## Install

```bash
cargo install assay-cli --locked
```

## Packaged member

The published crate includes
[`evidence_demo_profile.yaml`](evidence_demo_profile.yaml).

## Links

- [crates.io](https://crates.io/crates/assay-cli)
- [docs.rs](https://docs.rs/assay-cli)
- [repository](https://github.com/Rul1an/assay)
