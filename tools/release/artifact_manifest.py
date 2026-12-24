#!/usr/bin/env python3
"""Create or verify a canonical release-artifact checksum manifest."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import pathlib
import re
import stat
import sys
from typing import Any, NoReturn


SCHEMA = 1


SHA256 = re.compile(r"[0-9a-f]{64}\Z")


def fail(message: str) -> NoReturn:
    raise SystemExit(f"release manifest error: {message}")


def sha256(stream: Any) -> str:
    digest = hashlib.sha256()
    for chunk in iter(lambda: stream.read(1024 * 1024), b""):
        digest.update(chunk)
    return digest.hexdigest()


def normalize_artifact(root: pathlib.Path, raw: str) -> dict[str, Any]:
    try:
        raw.encode("utf-8", errors="strict")
    except UnicodeEncodeError:
        fail(f"artifact path is not UTF-8: {raw!r}")
    if not raw or "\0" in raw:
        fail(f"artifact path is not canonical: {raw!r}")
    path = pathlib.Path(raw)
    if path.is_absolute() or "\\" in raw:
        fail(f"artifact must be a portable relative path: {raw!r}")
    if (
        not path.parts
        or raw != path.as_posix()
        or any(part in {"", ".", ".."} for part in path.parts)
    ):
        fail(f"artifact path is not canonical: {raw!r}")
    flags = os.O_RDONLY | getattr(os, "O_CLOEXEC", 0) | getattr(os, "O_NOFOLLOW", 0)
    directory_flags = flags | getattr(os, "O_DIRECTORY", 0)
    descriptors: list[int] = []
    try:
        descriptors.append(os.open(root, directory_flags))
        for part in path.parts[:-1]:
            descriptors.append(os.open(part, directory_flags, dir_fd=descriptors[-1]))
        file_descriptor = os.open(path.parts[-1], flags, dir_fd=descriptors[-1])
        descriptors.append(file_descriptor)
        before = os.fstat(file_descriptor)
        if not stat.S_ISREG(before.st_mode):
            fail(f"artifact is not a regular file: {raw!r}")
        with os.fdopen(os.dup(file_descriptor), "rb") as stream:
            digest = sha256(stream)
        after = os.fstat(file_descriptor)
        stable_fields = ("st_dev", "st_ino", "st_size", "st_mtime_ns", "st_ctime_ns")
        if any(getattr(before, field) != getattr(after, field) for field in stable_fields):
            fail(f"artifact changed while hashing: {raw!r}")
    except OSError as error:
        fail(f"cannot safely open artifact {raw!r}: {error}")
    finally:
        for descriptor in reversed(descriptors):
            os.close(descriptor)
    return {
        "bytes": before.st_size,
        "path": path.as_posix(),
        "sha256": digest,
    }


def canonical_bytes(document: dict[str, Any]) -> bytes:
    try:
        return (
            json.dumps(document, ensure_ascii=False, separators=(",", ":"), sort_keys=True)
            + "\n"
        ).encode("utf-8")
    except UnicodeEncodeError:
        fail("manifest contains text that is not UTF-8")


def create(root: pathlib.Path, output: pathlib.Path, artifacts: list[str]) -> None:
    if not artifacts:
        fail("at least one artifact is required")
    if len(set(artifacts)) != len(artifacts):
        fail("artifact paths must be unique")
    records = [normalize_artifact(root, artifact) for artifact in artifacts]
    records.sort(key=lambda record: record["path"])
    output.write_bytes(canonical_bytes({"artifacts": records, "schema": SCHEMA}))


def verify(root: pathlib.Path, manifest: pathlib.Path) -> None:
    raw = manifest.read_bytes()
    try:
        document = json.loads(raw)
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        fail(f"manifest is not canonical UTF-8 JSON: {error}")
    if not isinstance(document, dict) or set(document) != {"artifacts", "schema"}:
        fail("manifest object keys differ from the schema")
    if type(document["schema"]) is not int or document["schema"] != SCHEMA:
        fail("unsupported schema")
    if not isinstance(document["artifacts"], list):
        fail("unsupported schema or malformed artifacts")
    if raw != canonical_bytes(document):
        fail("manifest bytes are not canonical")
    records = document["artifacts"]
    paths: list[str] = []
    for record in records:
        if not isinstance(record, dict) or set(record) != {"bytes", "path", "sha256"}:
            fail("artifact record keys differ from the schema")
        path = record["path"]
        byte_count = record["bytes"]
        digest = record["sha256"]
        if (
            not isinstance(path, str)
            or type(byte_count) is not int
            or byte_count < 0
            or not isinstance(digest, str)
            or not SHA256.fullmatch(digest)
        ):
            fail("artifact receipt field types are malformed")
        observed = normalize_artifact(root, path)
        if record != observed:
            fail(f"artifact receipt mismatch: {path}")
        paths.append(path)
    if not paths or paths != sorted(paths) or len(paths) != len(set(paths)):
        fail("artifact records must be non-empty, unique, and path-sorted")


def main() -> None:
    parser = argparse.ArgumentParser()
    subparsers = parser.add_subparsers(dest="command", required=True)
    create_parser = subparsers.add_parser("create")
    create_parser.add_argument("--root", required=True, type=pathlib.Path)
    create_parser.add_argument("--output", required=True, type=pathlib.Path)
    create_parser.add_argument("artifacts", nargs="+")
    verify_parser = subparsers.add_parser("verify")
    verify_parser.add_argument("--root", required=True, type=pathlib.Path)
    verify_parser.add_argument("--manifest", required=True, type=pathlib.Path)
    args = parser.parse_args()
    root = args.root.resolve(strict=True)
    if args.command == "create":
        create(root, args.output, args.artifacts)
    else:
        verify(root, args.manifest)


if __name__ == "__main__":
    main()
