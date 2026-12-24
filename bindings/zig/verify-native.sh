#!/usr/bin/env sh
set -eu

package_root=$(cd -- "$(dirname -- "$0")" && pwd)
archive=${1:?"usage: verify-native.sh <click-ffi-static-archive>"}
actual=$(mktemp "${TMPDIR:-/tmp}/click-zig-symbols.XXXXXX")
trap 'rm -f "$actual"' EXIT HUP INT TERM

nm -g --defined-only "$archive" \
    | awk '{print $3}' \
    | sed 's/^_//' \
    | grep '^click_' \
    | sort -u >"$actual"
cmp "$package_root/expected_symbols.txt" "$actual"
