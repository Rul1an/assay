#!/usr/bin/env python3
"""Validate conformance-run shape and cross-field consistency."""

from __future__ import annotations

import argparse
from collections import Counter
import json
from pathlib import Path
import re
import sys
from typing import Any
from urllib.parse import urlparse

sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from implementations import (  # noqa: E402
    ID_RE,
    ImplementationRegistryError,
    project_run_authorship,
    validate_image_reference,
)
from strict_json import MAX_JSON_DEPTH, load_strict_object  # noqa: E402


# The schema the scorer writes. A v2 record takes its case count from the corpus it names.
RUN_SCHEMA = "assay.privileged_mcp_action.conformance_run.v2"
# Still accepted, unchanged, for records scored against the fourteen-case corpus. One is
# published in conformance/public-runs/, and v1's schema document is report.v1.schema.json.
RUN_SCHEMA_V1 = "assay.privileged_mcp_action.conformance_run.v1"
V1_CASE_COUNT = 14
PROFILE = "privileged-mcp-action/v0"
# Captured from the capture document, never reconstructed from PROFILE.
SUITE = "privileged-mcp-action-v0"
FULL_SHA = re.compile(r"^[0-9a-f]{40}$")
SHA256 = re.compile(r"^sha256:[0-9a-f]{64}$")
# Every corpus a v2 run record or a v1 capture can be scored against, by the digest the pack,
# the capture and the record all carry, mapped to its case count. This is the one place a corpus
# size is written down. v1 and capture v0 fixed it at fourteen, and growing the corpus to
# sixteen would have meant changing that literal under an unchanged schema identity, which is
# the defect ERRATA.md records for candidate.1 to candidate.4. A new corpus adds a row here and
# the matching `allOf` clause in report.schema.json and capture.schema.json; the activation-kit
# tests hold all three to this table and the table to MANIFEST.json. Digest-to-count carries no
# expected outcome, so the capture host may read it.
CORPUS_CASE_COUNTS = {
    # candidate.5: 7 accept, 9 reject.
    "sha256:37f6b8689799543de97e89449090492e7f068a75ebcf8bb7c341b25403895ba5": 16,
}
MAX_CASE_COUNT = max(CORPUS_CASE_COUNTS.values())
STATUSES = {"match", "mismatch", "execution_error", "harness_error"}
CLAIM_NAMES = {
    "policy_decision_recorded",
    "caller_visible_denial",
    "upstream_delivery",
    "external_side_effect",
}
CLAIM_STATUSES = {"confirmed", "incomplete", "refuted"}
SOURCE_CLASSES = {
    "producer_reported",
    "issuer_attested",
    "receiver_receipt",
    "boundary_observed",
    "third_party_observed",
    "unknown",
}
MAX_RUN_RECORD_BYTES = 4 * 1024 * 1024
RUN_NON_CLAIMS = (
    "a matching run demonstrates agreement on the pinned corpus only",
    "a matching run does not establish implementation independence",
    "the scorer records but does not verify the pack's declared source commit",
    "the scorer does not assess security, compliance, or provider outcomes",
    "candidate process limits are operational bounds, not a sandbox",
)
REPRODUCTION_MODES = {
    "blind_from_spec",
    "from_spec_then_conformance",
    "commissioned_clean_room",
    "other_disclosed",
}
IMPLEMENTATION_REQUIRED_KEYS = {
    "name",
    "version",
    "source",
    "commit",
    "reproduction_mode",
}
IMPLEMENTATION_BINDING_KEYS = {"id", "image"}
IMPLEMENTATION_OPTIONAL_KEYS = {"authorship"}
TOP_LEVEL_KEYS = {
    "schema",
    "profile",
    "suite",
    "source_corpus_digest",
    "rendered_set_digest",
    "pack_sha256",
    "pack_declared_source_commit",
    "pack_provenance_verification",
    "implementation",
    "summary",
    "harness_errors",
    "cases",
    "non_claims",
    "capture_sha256",
}


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ValueError(message)


def expected_case_count(
    source_corpus_digest: object, *, document: str = RUN_SCHEMA + " record"
) -> int:
    """The case count a document must carry, or a refusal naming the unknown corpus.

    Every count check asks this function rather than the table, so a record, a capture and a pack
    cannot disagree about what one digest means.
    """
    count = (
        CORPUS_CASE_COUNTS.get(source_corpus_digest)
        if isinstance(source_corpus_digest, str)
        else None
    )
    require(
        count is not None,
        f"source_corpus_digest {source_corpus_digest} names no corpus a {document} "
        "can be scored against",
    )
    return count


def implementation_record(declared: dict[str, Any]) -> dict[str, Any]:
    """Carry the capture's declared identity. Shape-validated, never verified.

    Optional `id` and `image` follow only the capture; a run that named no
    image does not grow a field implying one.
    """
    record = {
        "name": declared["name"],
        "version": declared["version"],
        "source": declared["source"],
        "commit": declared["commit"],
        "reproduction_mode": declared["reproduction_mode"],
    }
    if declared.get("id") is not None:
        record["id"] = declared["id"]
        record["image"] = declared["image"]
    if "authorship" in declared and declared["authorship"] is not None:
        record["authorship"] = project_run_authorship(declared["authorship"])
    return record


# A capture state names what happened on the capture host; a run-record status
# names what the run concluded. The two vocabularies are joined in one place.
# Keys are capture_format.STATE_* values, kept as literals so this module does
# not import capture_format at load time (capture_format imports us).
STATE_TO_STATUS = {
    "candidate_error": "execution_error",
    "capture_error": "harness_error",
}


def report_case_from_observation(
    observation: dict[str, Any], expected_by_hash: dict[str, Any]
) -> dict[str, Any]:
    """Project one capture observation into a run-record case. The only projector."""
    from capture_format import STATE_OBSERVED, review_warnings

    result: dict[str, Any] = {
        "case_id": observation["case_id"],
        "input_sha256": observation["input_sha256"],
    }
    if observation["state"] != STATE_OBSERVED:
        status = STATE_TO_STATUS[observation["state"]]
        result.update(status=status, error=observation["error"])
        return result
    observed = observation["observed"]
    expected = expected_by_hash.get(observation["input_sha256"])
    if expected is None:
        result.update(
            status="harness_error",
            error="opaque case is absent from canonical expectations",
        )
        return result
    result.update(
        status="match" if observed == expected else "mismatch",
        observed=observed,
        exit_code=observation["exit_code"],
        stderr_present=observation["stderr_present"],
    )
    warnings = review_warnings(observation)
    if warnings:
        result["review_warnings"] = warnings
    return result


def require_run_record_binds_capture(
    report: dict[str, Any],
    capture: dict[str, Any],
    capture_digest: str,
    expected_by_hash: dict[str, Any],
) -> None:
    require(bool(SHA256.fullmatch(capture_digest)), "capture digest is malformed")
    require(
        report["capture_sha256"] == capture_digest,
        "capture_sha256 does not address the scored capture bytes",
    )
    require(
        report["suite"] == capture["suite"],
        "run record suite does not bind the scored capture",
    )
    for field in (
        "pack_sha256",
        "source_corpus_digest",
        "rendered_set_digest",
        "pack_declared_source_commit",
    ):
        require(
            report[field] == capture[field],
            f"run record {field} does not bind the scored capture",
        )
    require(
        report["implementation"] == implementation_record(capture["implementation"]),
        "run record implementation does not bind the scored capture",
    )
    projected = [
        report_case_from_observation(obs, expected_by_hash)
        for obs in capture["observations"]
    ]
    require(
        report["cases"] == projected,
        "run record cases do not bind the projected capture observations",
    )


def load_run_record(path: Path) -> Any:
    """Read one run record through the corpus-wide strict loader.

    The bounds are the same ones every hostile input in this corpus gets, which
    is the point: a second bounded reader here would be a second answer to what
    this project will parse.
    """
    return load_strict_object(
        path,
        label="run record",
        max_bytes=MAX_RUN_RECORD_BYTES,
        max_depth=MAX_JSON_DEPTH,
    )


def validate_normative_surface(value: dict[str, Any]) -> None:
    require(isinstance(value, dict), "observed result must be an object")
    integrity = value.get("bundle_integrity")
    require(integrity in {"pass", "fail"}, "observed bundle_integrity is invalid")
    if integrity == "fail":
        require(
            set(value) == {"bundle_integrity"},
            "integrity-fail observed result has surplus fields",
        )
        return

    verdict = value.get("verdict")
    require(verdict in {"valid", "invalid"}, "pass observed verdict is invalid")
    if verdict == "invalid":
        require(
            set(value) == {"bundle_integrity", "verdict"},
            "invalid observed result has surplus fields",
        )
        return

    require(
        set(value) == {"bundle_integrity", "verdict", "claims"},
        "valid observed result has missing or surplus fields",
    )
    claims = value["claims"]
    require(
        isinstance(claims, dict) and set(claims) == CLAIM_NAMES,
        "valid observed claims are incomplete or contain surplus claims",
    )
    for name, claim in claims.items():
        require(isinstance(claim, dict), f"{name} claim must be an object")
        status = claim.get("status")
        require(status in CLAIM_STATUSES, f"{name} claim status is invalid")
        if status == "incomplete":
            require(
                set(claim) == {"status"},
                f"{name} incomplete claim must omit source_class",
            )
        else:
            require(
                set(claim) == {"status", "source_class"},
                f"{name} decided claim must carry only status and source_class",
            )
            require(
                claim["source_class"] in SOURCE_CLASSES,
                f"{name} claim source_class is invalid",
            )


def validate_run_record(report: dict[str, Any]) -> None:
    schema = report.get("schema")
    require(schema in (RUN_SCHEMA, RUN_SCHEMA_V1), "unsupported schema")
    require(set(report) == TOP_LEVEL_KEYS, "run record has missing or surplus fields")
    require(report["profile"] == PROFILE, "run record profile mismatch")
    require(report["suite"] == SUITE, "run record suite mismatch")
    for field in ("source_corpus_digest", "rendered_set_digest", "pack_sha256", "capture_sha256"):
        require(bool(SHA256.fullmatch(report[field])), f"{field} is malformed")
    require(
        bool(FULL_SHA.fullmatch(report["pack_declared_source_commit"])),
        "pack_declared_source_commit is malformed",
    )
    require(
        report["pack_provenance_verification"] == "not_performed_by_scorer",
        "pack provenance verification value is unsupported",
    )

    implementation = report["implementation"]
    require(isinstance(implementation, dict), "implementation must be an object")
    allowed_keys = (
        IMPLEMENTATION_REQUIRED_KEYS
        | IMPLEMENTATION_BINDING_KEYS
        | IMPLEMENTATION_OPTIONAL_KEYS
    )
    require(
        set(implementation) >= IMPLEMENTATION_REQUIRED_KEYS
        and set(implementation) <= allowed_keys,
        "implementation has missing or surplus fields",
    )
    # `id` and `image` are optional and travel together, so a record cannot
    # name a registry row without naming the image bytes that row addresses.
    binding = set(implementation) & IMPLEMENTATION_BINDING_KEYS
    require(
        binding in (set(), IMPLEMENTATION_BINDING_KEYS),
        "implementation id and image must both be present or both be absent",
    )
    if binding:
        require(
            isinstance(implementation["id"], str)
            and bool(ID_RE.fullmatch(implementation["id"])),
            "implementation id is malformed",
        )
        try:
            validate_image_reference(implementation["image"])
        except ImplementationRegistryError as error:
            raise ValueError("implementation image is invalid: %s" % error) from error
    if "authorship" in implementation:
        try:
            project_run_authorship(implementation["authorship"])
        except ImplementationRegistryError as error:
            raise ValueError(f"implementation authorship is invalid: {error}") from error
    require(
        isinstance(implementation["name"], str) and bool(implementation["name"]),
        "implementation name is missing",
    )
    require(
        implementation["version"] is None
        or isinstance(implementation["version"], str),
        "implementation version is invalid",
    )
    source = urlparse(implementation.get("source", ""))
    require(
        source.scheme in {"http", "https"} and bool(source.netloc),
        "implementation source must be an absolute HTTP(S) URL",
    )
    require(
        bool(FULL_SHA.fullmatch(implementation.get("commit", ""))),
        "implementation commit is malformed",
    )
    require(
        implementation["reproduction_mode"] in REPRODUCTION_MODES,
        "implementation reproduction_mode is invalid",
    )

    cases = report["cases"]
    if schema == RUN_SCHEMA_V1:
        # v1 is read exactly as it was written: fourteen cases, whatever corpus it names.
        case_count = V1_CASE_COUNT
        require(
            isinstance(cases, list) and len(cases) == case_count,
            f"run must contain {case_count} cases",
        )
    else:
        # The corpus first, so an unknown corpus is refused as unknown and not as a count.
        case_count = expected_case_count(report["source_corpus_digest"])
        require(isinstance(cases, list), "cases must be a list")
        require(
            len(cases) == case_count,
            "run has %d cases; corpus %s has %d"
            % (len(cases), report["source_corpus_digest"], case_count),
        )
    require(all(isinstance(case, dict) for case in cases), "each case must be an object")
    expected_ids = [f"case-{index:03d}" for index in range(1, case_count + 1)]
    require(
        [case.get("case_id") for case in cases] == expected_ids,
        "case ids must be complete and ordered",
    )
    status_counts: Counter[str] = Counter()
    for case in cases:
        status = case.get("status")
        require(status in STATUSES, "case status is invalid")
        require(bool(SHA256.fullmatch(case.get("input_sha256", ""))), "case digest is malformed")
        status_counts[status] += 1
        if status in {"match", "mismatch"}:
            require(
                set(case)
                <= {
                    "case_id",
                    "input_sha256",
                    "status",
                    "observed",
                    "exit_code",
                    "stderr_present",
                    "review_warnings",
                },
                f"{status} case has surplus fields",
            )
            require("observed" in case, f"{status} case is missing observed result")
            validate_normative_surface(case["observed"])
            require(type(case.get("exit_code")) is int, f"{status} case is missing exit_code")
            require(
                isinstance(case.get("stderr_present"), bool),
                f"{status} case is missing stderr_present",
            )
            require("error" not in case, f"{status} case must not carry error")
            warnings = case.get("review_warnings", [])
            require(
                isinstance(warnings, list)
                and all(isinstance(warning, str) for warning in warnings),
                f"{status} review_warnings is invalid",
            )
        else:
            require(
                set(case) == {"case_id", "input_sha256", "status", "error"},
                f"{status} case has missing or surplus fields",
            )
            require(
                isinstance(case.get("error"), str) and bool(case["error"]),
                f"{status} case is missing error",
            )
            require("observed" not in case, f"{status} case must not carry observed result")

    summary = report["summary"]
    require(isinstance(summary, dict), "summary must be an object")
    expected_summary_keys = {
        "total",
        "match",
        "mismatch",
        "execution_error",
        "harness_error",
        "review_warnings",
    }
    require(set(summary) == expected_summary_keys, "summary has missing or surplus fields")
    require(
        all(type(summary[field]) is int and summary[field] >= 0 for field in expected_summary_keys),
        "summary counts must be non-negative integers",
    )
    require(summary["total"] == len(cases), "summary total does not match cases")
    for status in STATUSES:
        require(
            summary[status] == status_counts[status],
            f"summary {status} count does not match cases",
        )
    require(
        sum(status_counts.values()) == summary["total"],
        "case status counts do not match total",
    )
    harness_errors = report["harness_errors"]
    require(
        isinstance(harness_errors, list)
        and all(isinstance(error, str) and bool(error) for error in harness_errors),
        "harness_errors must contain non-empty strings",
    )
    warning_count = sum(len(case.get("review_warnings", [])) for case in cases)
    require(
        summary["review_warnings"] == warning_count,
        "summary review_warnings count does not match cases",
    )
    require(
        report["non_claims"] == list(RUN_NON_CLAIMS),
        "non_claims must match the fixed run-record claim ceiling",
    )


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    try:
        report = load_run_record(args.report)
        if not isinstance(report, dict):
            raise ValueError("run record must be an object")
        validate_run_record(report)
    except (
        OSError,
        ValueError,
        KeyError,
        TypeError,
        RecursionError,
        json.JSONDecodeError,
    ) as error:
        print(f"invalid conformance run record: {error}", file=__import__("sys").stderr)
        return 2
    print(f"validated {args.report}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
