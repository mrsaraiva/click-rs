#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
CLICK_FFI_REGENERATE_HEADER=1 \
    cargo build --manifest-path "$script_dir/Cargo.toml"
