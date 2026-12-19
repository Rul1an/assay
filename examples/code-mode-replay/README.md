# Code Mode replay: which write was denied?

Two scripts both report `finished`. Can you tell which one tried to write
`note.txt`? The inner MCP boundary recorded three denied writes. Only one
write request names a script in the declared turn.

## Try it offline

You need Python 3.9+ and Assay 9.1.0 or later on PATH, on macOS or Linux.
Start at the repository root. Pick a new output directory each time.

```sh
cd examples/code-mode-replay
assay --version
python3 replay.py first-run
```

The example packages a fixed synthetic capture and checks the following results
with the CLI. It needs no model, server, credentials or network.

| Package | What changed | With expected.json | Exit |
| --- | --- | --- | --- |
| capture.tar | Original log and receipts | matched | 0 |
| changed.tar | One byte in a denial, same inventory | digest | 2 |
| selection.tar | Only the first read, freshly packaged | expectation_mismatch | 2 |

**Try the last package twice.** The first command verifies the package against
its own inventory. The second also asks whether it contains the agreed inputs.
The refusal is intentional.

```sh
assay evidence verify-incident-package first-run/selection.tar
assay evidence verify-incident-package first-run/selection.tar --context expected.json
```

The first reports `package_verified` with `not_requested`. All three denials are
absent. A recipient needs a separate, trusted reference for the intended
selection. Here the example author fixed both input hashes before packaging.
The context also fixes the assessment time and invocation for replay. Its
`invocation.version` is 9.0.0 even when a newer verifier runs. Use the same
context for `capture.tar` or its stored assessment can be reported stale.

## Which script?

```sh
python3 replay.py second-run --correlate
```

| Receipt sequence | Decision | Reason | Link in this turn | Equal earlier request |
| --- | --- | --- | --- | --- |
| 0 | read_file allow | E_TOOL_UNCONSTRAINED | caller_asserted A | none |
| 1 | write_file deny | P_TOOL_NOT_ALLOWED | caller_asserted B | none |
| 2 | write_file deny | P_TOOL_NOT_ALLOWED | ambiguous, no ID and two candidates | 1 |
| 3 | write_file deny | P_TOOL_NOT_ALLOWED | unlinked, ID `other` is outside the turn | 1 |

Versions after 9.1.0 print the last column as `equal_to`. Assay 9.1.0 leaves it out.
The three writes ask for the same thing, yet only one names a script. Equal requests
do not show that one script sent all three.

The script displays the bundled inputs and joins by decision event ID.
To review **only the handoff**, use a fresh directory with `capture.tar`,
the separately agreed `expected.json` and the caller's `turn.json`. For this
small example, read just the two named objects after verification:

```sh
mkdir handoff
cp first-run/capture.tar expected.json turn.json handoff
(
  set -eu
  cd handoff
  assay evidence verify-incident-package capture.tar --context expected.json
  mkdir -m 700 selected
  object() {
    python3 -c 'import json, sys
print(next(x["sha256"] for x in json.load(open("expected.json"))["expectations"]
           if x["input_id"] == sys.argv[1]))' "$1"
  }
  tar -xOf capture.tar "objects/$(object wrap-decision-log)" > selected/decisions.ndjson
  tar -xOf capture.tar "objects/$(object wrap-request-receipts)" > selected/receipts.ndjson
  cat selected/decisions.ndjson
  assay evidence correlate-scripts --turn turn.json \
    --receipts selected/receipts.ndjson --decisions selected/decisions.ndjson
)
```

Match each `decision_event_id` to the decision's `id` for the tool and reason.
The log and receipts came from Assay 9.0.0 wrapping a mock stdio server at
`assay://example/inner`. Only `read_file` was on the allowlist. It had no
schema and the logging obligation was applied.

The two scripts, their completion reports and the isolated turn are scenario
assumptions. The requests were synthetic. The caller supplied the labels.
The files cannot establish who ran code, whether any tool executed, what
changed on disk or whether every request was captured. Real receipts include
raw requests. Keep them private.
