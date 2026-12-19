"""Compare what Goose showed with the tool calls Assay received.

The session and the script IDs come from Goose's own output, not from the receipts.
"""
import argparse
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile


def plain(text):
    """Model and tool text can carry terminal control characters. Show those as ?."""
    return "".join(c if c.isprintable() else "?" for c in str(text))


def host_view(path):
    """The session, and a [script ID, result] pair for each script in the order Goose ran them."""
    session, scripts = None, []
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line.startswith("{"):
            found = re.search(r"\b\d{8}_\d+\b", line)
            session = session or (found and found.group())
            continue
        for part in json.loads(line).get("message", {}).get("content", []):
            call = (part.get("toolCall") or {}).get("value") or {}
            if call.get("name", "").endswith("execute_javascript"):
                scripts.append([part["id"], None])
            elif part.get("type") == "toolResponse":
                # An ID can come back in a later turn, so fill the one that still waits.
                waiting = [script for script in scripts if script == [part["id"], None]]
                if waiting:
                    result = part["toolResult"]
                    texts = [c.get("text", "") for c in (result.get("value") or {}).get("content", [])]
                    waiting[0][1] = " ".join(texts) or result["status"]
    if not session or not scripts:
        sys.exit("No Goose session or Code Mode script found. Run Goose with --output-format stream-json.")
    return session, scripts


def main(folder):
    if not (folder / "goose-output.txt").exists():
        sys.exit(f"{folder / 'goose-output.txt'} is missing. Save Goose's output there with > goose-output.txt")
    session, scripts = host_view(folder / "goose-output.txt")
    for script, shown in scripts:
        print(f"Goose showed for {plain(script)}: {plain(shown or 'no result')}")
    sidecar = folder / "receipts.ndjson"
    receipts = [json.loads(line) for line in sidecar.read_text(encoding="utf-8").splitlines()] if sidecar.exists() else []
    if not receipts:
        sys.exit("In this run no tool call reached Assay. The script may have failed first, or used another server."
                 " Assay 9.1.0 or later is needed.")
    turn = {"scope": receipts[0]["scope"], "session": session, "script_ids": [script for script, _ in scripts]}
    with tempfile.TemporaryDirectory() as temporary:
        declared = Path(temporary, "turn.json")
        declared.write_text(json.dumps(turn), encoding="utf-8")
        run = subprocess.run(["assay", "evidence", "correlate-scripts", "--turn", declared,
                              "--receipts", sidecar, "--decisions", folder / "decisions.ndjson"],
                             stdout=subprocess.PIPE, timeout=30)
    if run.returncode:
        sys.exit(run.returncode)
    decisions = {}
    for line in (folder / "decisions.ndjson").read_text(encoding="utf-8").splitlines():
        event = json.loads(line)
        decisions[event["id"]] = event["data"]
    for row in json.loads(run.stdout):
        data = decisions[row["decision_event_id"]]
        note = row.get("agent-tool-call-request-id") or f"unknown ({row['script_correlation']})"
        equal = row.get("earlier_equal_sequence")
        print(f"request {row['sequence']}: {plain(data['tool'])} {data['decision']}, script {plain(note)}"
              + (f", same request as {equal}" if equal is not None else ""))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path, help="directory with goose-output.txt, receipts.ndjson and decisions.ndjson")
    main(parser.parse_args().run)
