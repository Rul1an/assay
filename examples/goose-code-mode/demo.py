"""Let Goose run one Code Mode script, then the same script with its own run() call at the end.

Needs goose, assay and python3 on PATH. A local stand-in answers for the model with that fixed
script, so there is no model, key or network. Goose keeps its settings in the new directory.
"""
import argparse
import http.server
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import threading

import report

HERE = Path(__file__).resolve().parent
SCRIPT = """async function run() {
  await tools.call("notes__add_note", {"text": "buy milk. "});
  return "finished";
}"""


class Model(http.server.BaseHTTPRequestHandler):
    """Answer the first request that offers tools with the script, and every other one with text."""

    def log_message(self, *_):
        pass

    def do_GET(self):
        self.reply("application/json", {"object": "list", "data": [{"id": "stand-in", "object": "model"}]})

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["content-length"])))
        message, finish = {"role": "assistant", "content": "done"}, "stop"
        if request.get("tools") and self.server.script:
            call = {"name": "execute_javascript", "arguments": json.dumps({"code": self.server.script})}
            message = {"role": "assistant",
                       "tool_calls": [{"index": 0, "id": "script_1", "type": "function", "function": call}]}
            self.server.script, finish = None, "tool_calls"
        answer = {"id": "stand-in", "created": 0, "model": "stand-in",
                  "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}}
        if request.get("stream"):
            parts = [{"index": 0, "delta": message, "finish_reason": None},
                     {"index": 0, "delta": {}, "finish_reason": finish}]
            self.reply("text/event-stream",
                       *({**answer, "object": "chat.completion.chunk", "choices": [part]} for part in parts))
        else:
            choice = {"index": 0, "message": message, "finish_reason": finish}
            self.reply("application/json", {**answer, "object": "chat.completion", "choices": [choice]})

    def reply(self, kind, *bodies):
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.end_headers()
        for body in bodies:
            text = json.dumps(body)
            self.wfile.write((text if kind == "application/json" else f"data: {text}\n\n").encode())
        if kind != "application/json":
            self.wfile.write(b"data: [DONE]\n\n")


def run(folder, script):
    folder.mkdir()
    server = http.server.HTTPServer(("127.0.0.1", 0), Model)
    server.script = script
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_port}"
    wrapped = ["assay", "mcp", "wrap", "--policy", str(HERE / "policy.yaml"), "--event-source", "assay://local/notes",
               "--decision-log", "decisions.ndjson", "--decision-log-new", "--request-receipts-out", "receipts.ndjson",
               "--", "python3", str(HERE / "notes_server.py")]
    goose = ["goose", "run", "--no-profile", "--provider", "openai", "--model", "stand-in",
             "--with-extension", "notes:" + shlex.join(wrapped), "--with-builtin", "code_execution",
             "--output-format", "stream-json", "--max-turns", "4", "--text", "Add the note."]
    env = {**os.environ, "GOOSE_PATH_ROOT": str(folder / "goose"), "GOOSE_MODE": "auto", "GOOSE_DISABLE_KEYRING": "1",
           "GOOSE_TELEMETRY_ENABLED": "false", "OPENAI_HOST": url, "OPENAI_BASE_URL": url + "/v1",
           "OPENAI_API_KEY": "not-a-key", "NO_PROXY": "127.0.0.1"}
    with open(folder / "goose-output.txt", "wb") as out, open(folder / "goose.err", "wb") as err:
        status = subprocess.run(goose, cwd=folder, env=env, stdin=subprocess.DEVNULL, stdout=out, stderr=err,
                                timeout=120).returncode
    server.shutdown()
    if status:
        sys.exit(f"goose returned {status}, see {folder / 'goose.err'}")


def main(out):
    if out.exists():
        sys.exit(f"{out} already exists. Pick a new directory.")
    out.mkdir(parents=True)
    for name, script in [("once", SCRIPT), ("twice", SCRIPT + "\nrun();")]:
        run(out / name, script)
        print(f"\n== {name}")
        report.main(out / name)
        print("notes.txt:", (out / name / "notes.txt").read_text(encoding="utf-8"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path, help="a new directory for both runs")
    main(parser.parse_args().out.resolve())
