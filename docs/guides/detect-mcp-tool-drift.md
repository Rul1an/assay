---
title: Detect MCP tool definition changes and diagnose P_TOOL_DRIFT
description: Reproduce P_TOOL_DRIFT with a mismatched pin. Distinguish tool definition drift from P_TOOL_UNOBSERVED and understand the limits of tool poisoning detection.
---

# How to detect a changed MCP tool definition

A tool can keep its name while its description or input schema changes.
Assay checks a pinned tool against the definition listed for that client
session. A mismatch after a complete listing can block the call with
`P_TOOL_DRIFT`.

## Can a pin detect tool poisoning?

A changed description can introduce instructions you never reviewed.
A pin can flag that change. It cannot tell whether the new text is malicious.
It also cannot detect harmful instructions already present when you approved
the pin, or a server that changes its behavior while returning the same definition.

## Reproduce a mismatch without changing the server

First run the [model-free Filesystem demo](block-mcp-tool-calls.md#see-a-write-get-blocked).
Confirm that both folder listings succeed. Keep the original policy and log.

For a separate negative control, repeat just the
[setup block](editor-mcp-recipe.md#try-the-filesystem-server-with-claude-code)
in a fresh terminal. Save the same replay script next to `files-mcp.json`.
Before the first replay in this second directory, run the following from
`files/`. It changes one hex digit of the expected description hash in the
**disposable demo policy**. The server still advertises its original definition.

```sh
python3 - <<'PY'
from pathlib import Path
p = Path("../policy.yaml")
text = p.read_text()
if "name: filesystem-demo\n" not in text or text.count("meta_hash: ") != 1:
    raise SystemExit("Use only the fresh Filesystem demo policy")
i = text.index("meta_hash: ") + len("meta_hash: ")
p.write_text(text[:i] + ("1" if text[i] == "0" else "0") + text[i+1:])
PY
(cd .. && python3 filesystem-replay.py)
```

The replay expects successful listings, so it should now exit 1 with
`Expected note.txt in both listings`. That message alone does not establish
the cause. Check the first decision in the second log:

```sh
python3 - <<'PY'
import json
with open("../decisions.ndjson") as log:
    row = json.loads(next(log))["data"]
    print(row["tool"], row["decision"], row["reason_code"])
PY
```

Expect `list_directory deny P_TOOL_DRIFT`. This demonstrates a mismatch.
In this experiment you changed the expected hash, so the result says nothing
about an actual server update.

## What should I do after tools/list_changed?

- **P_TOOL_UNOBSERVED** means Assay lacks an unambiguous current definition.
  Have the client refresh the list in the same session and wait for every page.
  [Check client-specific recovery steps](own-server-pins.md#when-a-pinned-tool-stops-working).
- **P_TOOL_DRIFT** means you should stop and compare the server label, tool
  name, input schema and description with the reviewed version. Keep the pin.
  Only if you accept the change, [obtain and validate a replacement](own-server-pins.md#pin-one-tool-without-a-checkout),
  start a fresh wrapped session and list again.

Changes only to annotations, title, output schema or `_meta` fall outside
the [pin comparison](../reference/config/policies.md#tool-pins).
