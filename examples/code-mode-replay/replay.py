"""Replay only the fixed synthetic example. Assay performs all package verification."""
import argparse
import json
from pathlib import Path
import subprocess


HERE = Path(__file__).resolve().parent
DECISIONS = HERE / "decisions.ndjson"
CONTEXT = ["--context", HERE / "expected.json"]


def evidence(*args, expected_exit=0):
    run = subprocess.run(["assay", "evidence", *args], stdout=subprocess.PIPE, timeout=30)
    if run.returncode != expected_exit:
        raise SystemExit(f"{args[0]} returned {run.returncode}, expected {expected_exit}")
    return json.loads(run.stdout)


def verify(package, context, *, expectation=None, refusal=None):
    report = evidence("verify-incident-package", package, *context,
                      expected_exit=2 if refusal else 0)
    if refusal:
        ok = report["outcome"] == "package_refused" and report["reason"] == refusal
    else:
        ok = report["outcome"] == "package_verified" and report["expectation"] == expectation
    if not ok:
        raise SystemExit(f"Unexpected verification result for {package.name}")
    print(package.name, report["outcome"], report["reason"] or report["expectation"])


def show_decisions(correlate):
    # These are the bundled synthetic inputs, not arbitrary archive contents.
    with DECISIONS.open("rb") as source:
        events = {event["id"]: event["data"] for event in map(json.loads, source)}
    if correlate:
        rows = evidence("correlate-scripts", "--turn", HERE / "turn.json",
                        "--receipts", HERE / "receipts.ndjson", "--decisions", DECISIONS)
        if len(rows) != len(events) or {r["decision_event_id"] for r in rows} != events.keys():
            raise SystemExit("Expected one correlation row per example decision")
        links = {r["decision_event_id"]: r for r in rows}
    for event_id, data in events.items():
        fields = [data["tool"], data["decision"], data["reason_code"]]
        if correlate:
            link = links[event_id]
            fields += [link["script_correlation"], link.get("agent-tool-call-request-id", "-")]
            if "earlier_equal_sequence" in link:  # added after 9.1.0
                equal = link["earlier_equal_sequence"]
                fields.append(f"equal_to={'-' if equal is None else equal}")
        print(event_id, *fields)


def main(out, correlate):
    out.mkdir(mode=0o700)
    full = out / "capture.tar"
    evidence("prepare-incident-package", "--decision-log", DECISIONS,
             "--request-receipts", HERE / "receipts.ndjson", *CONTEXT, "--out", full)
    verify(full, CONTEXT, expectation="matched")

    # Change one byte in a copy. Keep the original inventory.
    with full.open("rb") as archive:
        raw = archive.read(65537)
    if len(raw) > 65536:
        raise SystemExit("Unexpected example archive size")
    marker = b"P_TOOL_NOT_ALLOWED"
    if marker not in raw:
        raise SystemExit("Missing denial in the example")
    changed = out / "changed.tar"
    changed.write_bytes(raw.replace(marker, b"P_TOOL_NOT_ALLOWEX", 1))
    verify(changed, CONTEXT, refusal="digest")

    # Package the original first line alone, with its own valid inventory.
    selection = out / "selection.tar"
    first = out / "first.ndjson"
    with DECISIONS.open("rb") as source:
        first.write_bytes(source.readline(65536))
    evidence("prepare-incident-package", "--decision-log", first, "--out", selection)
    verify(selection, [], expectation="not_requested")
    verify(selection, CONTEXT, refusal="expectation_mismatch")

    show_decisions(correlate)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path, help="a new directory for the example packages")
    parser.add_argument("--correlate", action="store_true", help="also run correlate-scripts")
    args = parser.parse_args()
    try:
        main(args.out, args.correlate)
    except FileExistsError:
        raise SystemExit("Choose a new directory. Existing files are left untouched.")
