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

## Check that a damaged copy fails

Keep the original intact. In the same shell, copy only the first 512 bytes:

```sh
head -c 512 "$receiver/incident.tar" > "$receiver/incomplete.tar"
assay evidence verify-incident-package "$receiver/incomplete.tar"
```

Expect exit code 2 and `package_refused` with reason `input_shape` for this
truncation. Do not treat a missing or failed verification as a pass.

Remember the last call in the demo. Assay allowed the parent listing, but
the Filesystem server refused it. The verified log records the forwarding
decision. You need the separate server response to explain why the listing failed.
