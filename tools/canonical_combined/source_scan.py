#!/usr/bin/env python3
"""Lexical anti-fake preflight; mutation/trace checks are independent evidence."""

from __future__ import annotations

import pathlib
import re
import sys


FORBIDDEN = {
    "golden update switch": "--update-golden",
    "golden fixture read": "read_to_string",
    "manual ANSI escape": "\\x1b",
    "process spawning": "std::process::Command",
    "private Rust module": "click::invocation::",
    "ambient current directory": "current_dir(",
    "ambient environment lookup": "std::env::var(",
    "ambient environment lookup (OS strings)": "std::env::var_os(",
    "embedded Rust file": "include_bytes!(",
    "embedded Rust text": "include_str!(",
    "Rust file open": "File::open(",
    "Rust file read": "fs::read(",
    "C file open": "fopen(",
    "C process execution": "system(",
    "C pipe execution": "popen(",
    "C++ process execution": "std::system(",
    "dynamic library probing": "dlopen(",
}

FORBIDDEN_PATTERNS = {
    "Rust process spawning": r"std\s*::\s*process\s*::\s*Command",
    "Rust filesystem access": r"std\s*::\s*fs\s*::|File\s*::\s*open\s*\(",
    "Rust ambient environment": r"std\s*::\s*env\s*::\s*var(?:_os)?\s*\(",
    "C/C++ file access": r"\b(?:fopen|freopen|open|ifstream)\s*\(",
    "C/C++ process spawning": r"\b(?:system|popen|fork|exec[a-z]*|posix_spawn)\s*\(",
    "dynamic loading": r"\b(?:dlopen|LoadLibrary[A-Z]*)\s*\(",
    "preprocessor indirection": r"^\s*#\s*define\b",
}

ALLOWED_INCLUDES = {
    ".c": {
        "click.h", "assert.h", "stdatomic.h", "stdint.h", "stdio.h",
        "stdlib.h", "string.h", "threads.h",
    },
    ".cpp": {
        "click.hpp", "atomic", "cassert", "cstdint", "cstring", "iostream",
        "thread", "vector",
    },
}


def main() -> None:
    if len(sys.argv) != 2:
        raise SystemExit("usage: source_scan.py REPOSITORY_ROOT")
    root = pathlib.Path(sys.argv[1])
    sources = sorted((root / "tests/canonical_combined").glob("**/*"))
    checked = 0
    for path in sources:
        if path.suffix not in {".rs", ".c", ".cpp", ".toml"}:
            continue
        text = path.read_text(encoding="utf-8")
        checked += 1
        for label, needle in FORBIDDEN.items():
            if needle in text:
                raise SystemExit(f"{path}: forbidden {label}")
        for label, pattern in FORBIDDEN_PATTERNS.items():
            if re.search(pattern, text, re.MULTILINE):
                raise SystemExit(f"{path}: forbidden {label}")
        if path.suffix in ALLOWED_INCLUDES:
            includes = set(re.findall(r'^\s*#\s*include\s*[<"]([^>"]+)[>"]', text, re.MULTILINE))
            unexpected = includes - ALLOWED_INCLUDES[path.suffix]
            if unexpected:
                raise SystemExit(f"{path}: non-allowlisted includes {sorted(unexpected)}")
        if path.suffix == ".rs":
            if re.search(r"\buse\s+[^;]+\s+as\s+\w+\s*;", text):
                raise SystemExit(f"{path}: aliased imports are forbidden in canonical source")
            if re.search(r"^\s*(?:(?:pub\s+)?mod\s+\w+\s*;|extern\s+crate\b)", text, re.MULTILINE):
                raise SystemExit(f"{path}: extra module/dependency indirection is forbidden")
        if re.search(r'"[0-9a-fA-F]{48,}"', text):
            raise SystemExit(f"{path}: suspicious embedded hex fixture")
        if re.search(r"(?:expected|golden)_(?:output|result|snapshot|events)", text, re.I):
            raise SystemExit(f"{path}: suspicious expected-result table")
    if checked < 4:
        raise SystemExit("canonical source inventory unexpectedly small")
    print(f"canonical lexical source scan: {checked} files passed", file=sys.stderr)


if __name__ == "__main__":
    main()
