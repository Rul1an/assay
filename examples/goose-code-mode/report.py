"""Compare what Goose showed with the tool calls Assay received.

python3 report.py <directory with goose.jsonl, receipts.ndjson and decisions.ndjson>

The session and the script IDs come from Goose's own output, not from the receipts.
"""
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
    """Session, script IDs and the result Goose showed for each script."""
    session, scripts = None, {}
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line.startswith("{"):
            found = re.search(r"\b\d{8}_\d+\b", line)
            session = session or (found and found.group())
            continue
        for part in json.loads(line).get("message", {}).get("content", []):
            call = part.get("toolCall", {}).get("value") or {}
            if call.get("name", "").endswith("execute_javascript"):
                scripts[part["id"]] = "no result"
            elif part.get("type") == "toolResponse" and part["id"] in scripts:
                result = part["toolResult"]
                scripts[part["id"]] = " ".join(c.get("text", "") for c in result.get("value", {}).get("content", [])) or result["status"]
    if not session or not scripts:
        sys.exit("No Goose session or Code Mode script found. Run Goose with --output-format stream-json.")
    return session, scripts


def main(folder):
    if not (folder / "receipts.ndjson").exists():
        sys.exit(f"No receipts in {folder}: no tool call reached Assay. Check `assay --version` (9.1.0 or later)"
                 " and Goose's messages.")
    session, scripts = host_view(folder / "goose.jsonl")
    receipts = [json.loads(line) for line in (folder / "receipts.ndjson").read_text(encoding="utf-8").splitlines()]
    turn = {"scope": receipts[0]["scope"], "session": session, "script_ids": list(scripts)}
    with tempfile.TemporaryDirectory() as temporary:
        declared = Path(temporary, "turn.json")
        declared.write_text(json.dumps(turn), encoding="utf-8")
        run = subprocess.run(["assay", "evidence", "correlate-scripts", "--turn", declared,
                              "--receipts", folder / "receipts.ndjson", "--decisions", folder / "decisions.ndjson"],
                             stdout=subprocess.PIPE, timeout=30)
    if run.returncode:
        sys.exit(run.returncode)
    decisions = {}
    for line in (folder / "decisions.ndjson").read_text(encoding="utf-8").splitlines():
        event = json.loads(line)
        decisions[event["id"]] = event["data"]
    for script, shown in scripts.items():
        print(f"Goose showed for {plain(script)}: {plain(shown)}")
    for row in json.loads(run.stdout):
        data = decisions[row["decision_event_id"]]
        note = row.get("agent-tool-call-request-id") or row["script_correlation"]
        equal = row.get("earlier_equal_sequence")
        print(f"request {row['sequence']}: {plain(data['tool'])} {data['decision']}, script {plain(note)}"
              + (f", same request as {equal}" if equal is not None else ""))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(Path(sys.argv[1]))
