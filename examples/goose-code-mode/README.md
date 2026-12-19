# Goose Code Mode: did the script run twice?

Goose says `finished`. The note was saved twice.

In Code Mode, Goose adds its own `run();` after the model's script. If the script
already calls `run()`, every tool call in it happens twice, and Goose still shows one
result ([goose#13744](https://github.com/aaif-goose/goose/issues/13744)). Since 1.64.0
Goose asks the model not to do that. A script that does it anyway still runs twice.

Put Assay between Goose and your MCP server to see what was really sent.

## See it happen

You need `goose`, `assay` 9.1.0 or later ([install](../../docs/getting-started/installation.md))
and Python 3.9+ on macOS or Linux. A local stand-in plays the model, so there is no key,
cost or network. Your Goose settings stay untouched. Pick a new directory for each run.

```sh
cd examples/goose-code-mode
python3 demo.py /tmp/goose-demo
```

```text
== once
Goose showed for script_1: Result: "finished"
request 0: add_note allow, script script_1
notes.txt: buy milk.

== twice
Goose showed for script_1: Result: "finished"
request 0: add_note allow, script script_1
request 1: add_note allow, script script_1, same request as 0
notes.txt: buy milk. buy milk.
```

Assay 9.1.0 shows both requests but not yet `same request as 0`. That needs a newer
version or a build from this repository.

No Goose at hand? Read a recorded run: `python3 report.py capture`

## Check your own session

This uses your own Goose and model. Start in `examples/goose-code-mode`:

```sh
example=$PWD
mkdir -m 700 /tmp/my-goose-run && cd /tmp/my-goose-run
goose run --with-builtin code_execution --output-format stream-json \
  --with-extension "notes:assay mcp wrap --policy '$example/policy.yaml' \
--event-source assay://local/notes --decision-log decisions.ndjson --decision-log-new \
--request-receipts-out receipts.ndjson -- python3 '$example/notes_server.py'" \
  --text "Save the note 'buy milk' once." > goose-output.txt
python3 "$example/report.py" .
```

For your own server, replace everything after `--` and list its tools in
`policy.yaml`. Assay blocks tools that are not listed. Use a new directory per run.

## Read it with care

- A repeated request is not always a mistake. Scripts may retry on purpose.
- The report shows what reached Assay. It does not prove that the tool ran or what
  it changed. In this demo `notes.txt` shows that.
- The script names come from Goose. Assay does not verify them. `script unknown` means
  that the request fits no single script in `goose-output.txt`: no matching name, a name
  used twice, or another session.
- `receipts.ndjson` holds full requests, including your working directory. Keep it
  private.

The recorded run was made on macOS with Goose 1.63.0 and Assay 9.1.0. More about the
files: [request and decision receipts](../../docs/guides/request-decision-receipts.md).
