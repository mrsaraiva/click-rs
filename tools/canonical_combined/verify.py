#!/usr/bin/env python3
"""Validate live canonical driver records and emit normalized evidence."""

from __future__ import annotations

import base64
import hashlib
import json
import pathlib
import re
import sys
from typing import Any


RUN_ID = re.compile(r"[0-9a-f]{32}\Z")
HEX = re.compile(r"(?:[0-9a-f]{2})*\Z")


def fail(message: str) -> None:
    raise SystemExit(f"canonical verification failed: {message}")


def load(path: pathlib.Path) -> dict[str, Any]:
    try:
        record = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        fail(f"{path.name}: invalid UTF-8 JSON: {error}")
    if not isinstance(record, dict):
        fail(f"{path.name}: record is not an object")
    if record.get("schema") != 1:
        fail(f"{path.name}: unsupported schema")
    run_id = record.get("run_id")
    if not isinstance(run_id, str) or not RUN_ID.fullmatch(run_id):
        fail(f"{path.name}: invalid run_id")
    return record


def decode_hex(value: Any, label: str) -> bytes:
    if not isinstance(value, str) or not HEX.fullmatch(value):
        fail(f"{label}: not canonical lowercase even-length hex")
    return bytes.fromhex(value)


def normalized(record: dict[str, Any]) -> bytes:
    copy = dict(record)
    copy["run_id"] = "<RUN_ID>"
    return json.dumps(copy, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()


def digest(record: dict[str, Any]) -> str:
    return hashlib.sha256(normalized(record)).hexdigest()


def validate_full(record: dict[str, Any]) -> None:
    expected = {
        "schema", "adapter", "run_id", "capabilities", "excluded", "graph",
        "runs", "completion", "host_audit", "public_trace",
    }
    if set(record) != expected or record["adapter"] != "rust":
        fail("Rust full record keys/adapter drifted")
    graph = record["graph"]
    if set(graph) != {"nodes", "parameters", "registrations", "snapshot_hex"}:
        fail("Rust graph record keys drifted")
    decode_hex(graph["snapshot_hex"], "Rust graph snapshot")
    if min(graph["nodes"], graph["parameters"], graph["registrations"]) <= 0:
        fail("Rust graph inventory is empty")

    seen_runs: set[str] = set()
    for run in record["runs"]:
        expected_run = {
            "run", "invocation_id", "outcome", "exit_code", "events",
            "stdout_hex", "stderr_hex", "combined_hex", "snapshot_hex",
            "pending_render_slot",
        }
        if set(run) != expected_run or run["run"] in seen_runs:
            fail("Rust run keys or uniqueness drifted")
        seen_runs.add(run["run"])
        derived_stdout = bytearray()
        derived_stderr = bytearray()
        derived_combined = bytearray()
        for sequence, event in enumerate(run["events"]):
            if event["sequence"] != sequence:
                fail(f"{run['run']}: non-contiguous event sequence")
            payload = decode_hex(event["bytes_hex"], f"{run['run']} event")
            derived_combined.extend(payload)
            if event["stream"] == "stdout":
                derived_stdout.extend(payload)
            elif event["stream"] == "stderr":
                derived_stderr.extend(payload)
            else:
                fail(f"{run['run']}: invalid stream")
        pending = run["pending_render_slot"]
        if pending is None:
            stdout = decode_hex(run["stdout_hex"], f"{run['run']} stdout")
            stderr = decode_hex(run["stderr_hex"], f"{run['run']} stderr")
            combined = decode_hex(run["combined_hex"], f"{run['run']} combined")
            if (bytes(derived_stdout), bytes(derived_stderr), bytes(derived_combined)) != (
                stdout, stderr, combined
            ):
                fail(f"{run['run']}: derived output mismatch")
        else:
            if not isinstance(pending, dict) or set(pending) != {
                "slot_id", "render_request_id", "event_sequence", "stream",
            }:
                fail(f"{run['run']}: malformed pending render slot")
            if (
                type(pending["slot_id"]) is not int
                or type(pending["render_request_id"]) is not int
                or type(pending["event_sequence"]) is not int
                or pending["slot_id"] <= 0
                or pending["render_request_id"] <= 0
            ):
                fail(f"{run['run']}: nonpositive pending render identity")
            if pending["event_sequence"] != len(run["events"]):
                fail(f"{run['run']}: pending render insertion sequence differs")
            if pending["stream"] not in {"stdout", "stderr"}:
                fail(f"{run['run']}: invalid pending render stream")
            if any(run[field] is not None for field in ("stdout_hex", "stderr_hex", "combined_hex")):
                fail(f"{run['run']}: unresolved result advertised derived output")
            if run["snapshot_hex"] is None:
                fail(f"{run['run']}: unresolved result omitted its renderer artifact")
        if run["snapshot_hex"] is not None:
            decode_hex(run["snapshot_hex"], f"{run['run']} snapshot")
    required_runs = {
        "success", "alias", "collection", "prompt", "help", "constraint_error",
        "range_boundary", "explicit_exit", "callback_failure", "concurrent_a", "concurrent_b",
    }
    if seen_runs != required_runs:
        fail("Rust capability run set drifted")
    if [item["value"] for item in record["completion"]["items"]] != ["alice", "alex"]:
        fail("structured completion callback was not exercised")
    if len(record["host_audit"]) != 3 or not all(
        operation.startswith(("line:", "hidden:")) for operation in record["host_audit"]
    ):
        fail("interactive host script was not consumed exactly")
    expected_trace = [
        {
            "run": run["run"],
            "sequence": event["sequence"],
            "family": "output",
            "stream": event["stream"],
            "origin": event["origin"],
            "bytes_hex": event["bytes_hex"],
        }
        for run in record["runs"]
        for event in run["events"]
    ]
    if record["public_trace"] != expected_trace:
        fail("public trace is not the exact ordered projection of all run events")


def find_run(record: dict[str, Any], name: str) -> dict[str, Any]:
    return next(run for run in record["runs"] if run["run"] == name)


def validate_ffi(record: dict[str, Any], adapter: str) -> None:
    if record.get("adapter") != adapter:
        fail(f"expected {adapter} adapter")
    decode_hex(record.get("graph_snapshot_hex"), f"{adapter} graph snapshot")
    result = record.get("result")
    if not isinstance(result, dict) or result.get("run") != "main":
        fail(f"{adapter}: malformed result")
    pending_render_slot = result.get("pending_render_slot")
    if pending_render_slot is True or isinstance(pending_render_slot, dict):
        if result.get("stdout_hex") is not None:
            fail(f"{adapter}: unresolved result advertised derived stdout")
    else:
        decode_hex(result.get("stdout_hex"), f"{adapter} stdout")


def scan_secret(record_bytes: bytes, secret: bytes, label: str) -> None:
    forms = {
        secret,
        secret.hex().encode(),
        secret.hex().upper().encode(),
        base64.b64encode(secret),
        base64.urlsafe_b64encode(secret),
        hashlib.sha256(secret).hexdigest().encode(),
    }
    for form in forms:
        if form and form in record_bytes:
            fail(f"{label}: secret representation leaked")


def main() -> None:
    if len(sys.argv) != 4:
        fail("usage: verify.py ARTIFACT_DIRECTORY CLICK_HEADER FFI_LIBRARY")
    directory = pathlib.Path(sys.argv[1])
    header_path = pathlib.Path(sys.argv[2])
    library_path = pathlib.Path(sys.argv[3])
    try:
        header_sha256 = hashlib.sha256(header_path.read_bytes()).hexdigest()
        library_sha256 = hashlib.sha256(library_path.read_bytes()).hexdigest()
    except OSError as error:
        fail(f"cannot hash exact ABI inputs: {error}")
    records = {path.stem: load(path) for path in sorted(directory.glob("*.json"))}
    required = {
        "rust-baseline-a", "rust-baseline-b", "rust-region", "rust-host",
        "rust-config", "rust-secret-a", "rust-secret-b", "rust-ffi-success",
        "rust-ffi-error", "c-success", "c-error", "cpp-success", "cpp-error",
    }
    if set(records) != required:
        fail(f"artifact set drifted: {sorted(set(records) ^ required)}")

    for name in (
        "rust-baseline-a", "rust-baseline-b", "rust-region", "rust-host",
        "rust-config", "rust-secret-a", "rust-secret-b",
    ):
        validate_full(records[name])

    baseline_a = records["rust-baseline-a"]
    baseline_b = records["rust-baseline-b"]
    if digest(baseline_a) != digest(baseline_b):
        fail("run ID affected Rust semantic hash")
    if baseline_a["graph"]["snapshot_hex"] != records["rust-region"]["graph"]["snapshot_hex"]:
        fail("environment mutation changed command configuration")
    if find_run(baseline_a, "success")["outcome"] == find_run(records["rust-region"], "success")["outcome"]:
        fail("closed environment mutation did not change callback result")
    if find_run(baseline_a, "prompt")["outcome"] == find_run(records["rust-host"], "prompt")["outcome"]:
        fail("interactive host mutation did not change callback result")
    if baseline_a["graph"]["snapshot_hex"] == records["rust-config"]["graph"]["snapshot_hex"]:
        fail("constraint configuration mutation did not change command snapshot")
    if (
        find_run(baseline_a, "range_boundary")["outcome"]["kind"],
        find_run(records["rust-config"], "range_boundary")["outcome"]["kind"],
    ) != ("error", "completed"):
        fail("constraint mutation did not change boundary behavior")
    secret_a = records["rust-secret-a"]
    secret_b = records["rust-secret-b"]
    if digest(secret_a) != digest(secret_b):
        fail("equal-length hidden input altered public artifacts")
    scan_secret(normalized(secret_a), b"token-A1", "secret-a")
    scan_secret(normalized(secret_b), b"token-B2", "secret-b")

    adapters = {
        "rust-ffi-success": "rust-ffi-current",
        "rust-ffi-error": "rust-ffi-current",
        "c-success": "c", "c-error": "c",
        "cpp-success": "cpp", "cpp-error": "cpp",
    }
    for name, adapter in adapters.items():
        validate_ffi(records[name], adapter)
    common_snapshot = records["rust-ffi-success"]["graph_snapshot_hex"]
    for name in ("c-success", "cpp-success", "c-error", "cpp-error", "rust-ffi-error"):
        if records[name]["graph_snapshot_hex"] != common_snapshot:
            fail(f"{name}: common ABI graph snapshot differs")
    rust_success = records["rust-ffi-success"]["result"]
    for name in ("c-success", "cpp-success"):
        result = records[name]["result"]
        if (
            result["exit_code"], result["stdout_hex"], result["event_count"], result["value_i64"]
        ) != (
            rust_success["exit_code"], rust_success["stdout_hex"],
            len(rust_success["events"]), rust_success["outcome"]["value"]["value"],
        ):
            fail(f"{name}: current ABI success parity differs")
        if records[name]["concurrent_successes"] != 2:
            fail(f"{name}: concurrency probe failed")
        if records[name]["callback_max_active"] != 1:
            fail(f"{name}: shared callback adapter was not serialized")
    c_success = records["c-success"]["result"]
    c_events = c_success["events"]
    translated_rust_events = [
        {
            "sequence": event["sequence"],
            "stream": 1 if event["stream"] == "stdout" else 2,
            "origin": {
                "click": 1,
                "callback": 2,
                "interactive": 3,
                "renderer": 4,
            }[event["origin"]],
            "bytes_hex": event["bytes_hex"],
        }
        for event in rust_success["events"]
    ]
    if (
        c_success["stderr_hex"], c_success["snapshot_hex"],
        c_events,
    ) != (
        rust_success["stderr_hex"], "",
        translated_rust_events,
    ):
        fail("C authoritative event/stderr/result-snapshot parity differs")
    if records["c-success"].get("callback_drops") != 1:
        fail("C callback userdata did not drop exactly once")
    if records["c-success"].get("malformed_receipts") != 2:
        fail("C malformed output/owner receipts were not rejected neutrally")
    if records["cpp-success"].get("raii_move_receipts") != 1:
        fail("C++ move-only receipt transition failed")
    rust_error = records["rust-ffi-error"]["result"]
    for name in ("c-error", "cpp-error"):
        result = records[name]["result"]
        if result["exit_code"] == 0 or result["event_count"] != 0 or result["stdout_hex"]:
            fail(f"{name}: malformed-receipt/parser mutation did not select clean error")
    c_error = records["c-error"]["result"]
    if (
        c_error["outcome"], c_error["exit_code"], c_error["stderr_hex"],
        c_error["snapshot_hex"], c_error["events"],
    ) != (
        5, rust_error["exit_code"], rust_error["stderr_hex"],
        rust_error["snapshot_hex"], [],
    ):
        fail("C structured error/snapshot parity differs")

    evidence = {
        "schema": 1,
        "status": "pass",
        "drivers": sorted(record["adapter"] for record in records.values()),
        "full_graph": {
            "nodes": baseline_a["graph"]["nodes"],
            "parameters": baseline_a["graph"]["parameters"],
            "registrations": baseline_a["graph"]["registrations"],
            "semantic_sha256": digest(baseline_a),
        },
        "ffi_current": {
            "header_sha256": header_sha256,
            "library_sha256": library_sha256,
            "command_snapshot_sha256": hashlib.sha256(bytes.fromhex(common_snapshot)).hexdigest(),
            "snapshot_bytes": len(common_snapshot) // 2,
            "success_stdout_bytes": len(rust_success["stdout_hex"]) // 2,
        },
        "anti_fake": {
            "run_id_normalized": True,
            "environment_mutation": True,
            "host_mutation": True,
            "configuration_mutation": True,
            "hidden_secret_non_disclosure": True,
            "malformed_input_mutation": True,
            "malformed_receipt_rejection": True,
            "callback_serialization": True,
        },
        "boundaries": {
            "cpp_wrapper": records["cpp-success"]["evidence_boundary"],
            "deferred_adapters": ["zig", "go", "csharp", "node", "rich-click"],
            "native_internal_trace": "not exposed by current public core/ABI",
            "source_scanner": "lexical preflight, not an obfuscation-resistant security sandbox",
        },
    }
    print(json.dumps(evidence, sort_keys=True, separators=(",", ":")))


if __name__ == "__main__":
    main()
