---
title: Verify MCP tool call decisions offline
description: Turn an MCP decision log into an incident package, verify it in an empty directory and check that a truncated copy fails.
---

# How to verify MCP tool call decisions offline

Use `assay evidence prepare-incident-package` to package a wrapper decision log.
A recipient can check the package with `assay evidence verify-incident-package`
without reconnecting to the MCP server or calling a model.

This [experimental Unix workflow](../reference/product-support.md#wrap-session-to-offline-verified-incident-package-wrap-session-offline-verified-incident-package)
checks the supplied records under a verification context. It cannot establish
that the sender recorded every call, that you trust the sender, or that the
server performed an allowed operation.

## Create a package from four decisions

Use the successful [Filesystem replay](block-mcp-tool-calls.md#see-a-write-get-blocked)
on macOS or Linux. Start in its `files/` directory. After installation and
replay, you can disconnect from the network. The following commands use the
same installed CLI and its default verification context on both sides.

```sh
cd ..
umask 077
assay evidence prepare-incident-package --decision-log decisions.ndjson --out incident.tar
```

Look for `"outcome":"package_verified"`. Use disposable data here.
Review logs for sensitive content before sharing any package.

## Check the package in an empty directory

Copy only the archive. This simulates the receiver on the same machine.

```sh
receiver=$(mktemp -d)
cp incident.tar "$receiver/"
(cd "$receiver" && assay evidence verify-incident-package incident.tar)
```

For this replay, expect exit code 0, `outcome` equal to `package_verified`
and `counts.examined` equal to 4. Compare `artifact_sha256` with the value
from preparation. For a real handoff, agree on the expected digest through
a trusted channel and [supply the same explicit context](agent-golden-path.md#2-agree-a-context-before-preparation)
to both commands.

## Read the four decisions

**Assay 9.3.0** supports JSON only. Keep the report above and skip to
[the damaged copy](#check-that-a-damaged-copy-fails). If your
`assay evidence verify-incident-package --help` lists `human` under `--format`
(available on main after 9.3.0), try this in the same shell:

```sh
(cd "$receiver" && assay evidence verify-incident-package incident.tar --format human)
```

Look for `Package verified` and the same SHA-256. Find the write by **Call ID**.
Rows appear in assessment order, which can differ from the replay order below.

| Call ID | Tool | Policy | Forwarding | What the replay showed |
| --- | --- | --- | --- | --- |
| `req_3` | `list_directory` | `allow_with_obligations` | `allow` | The folder contained `note.txt`. |
| `req_4` | `write_file` | `deny` | `deny` | The policy allowed only listing (`P_TOOL_NOT_ALLOWED`). |
| `req_5` | `list_directory` | `allow_with_obligations` | `allow` | The file `new.txt` was absent. |
| `req_6` | `list_directory` | `allow_with_obligations` | `allow` | Filesystem refused the parent directory. |

**Policy** records the rule's decision, including any obligations.
**Forwarding** says whether Assay permitted sending the call.
The last column comes from the live replay. The package alone cannot
tell you what the server returned or whether a file changed.

## Check that a damaged copy fails

Keep the original intact. In the same shell, copy only the first 512 bytes:

```sh
head -c 512 "$receiver/incident.tar" > "$receiver/incomplete.tar"
assay evidence verify-incident-package "$receiver/incomplete.tar"
```

Expect exit code 2 and `package_refused` with reason `input_shape` for this
truncation. Do not treat a missing or failed verification as a pass.

With `--format human`, the same damaged copy gives `Package refused (input_shape)`
and exit 2 without any decision rows.
