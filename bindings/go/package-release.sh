#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 2 ]]; then
    echo "usage: $0 VERSION OUTPUT_DIR" >&2
    exit 2
fi

version=$1
output_dir=$2
if [[ ! $version =~ ^[0-9A-Za-z][0-9A-Za-z.+-]*$ ]]; then
    echo "invalid version: $version" >&2
    exit 2
fi

script_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo_root=$(cd "$script_dir/../.." && pwd)
expected_header_hash=0d1573d15426de95682b0b0206b9453f3cac5c73f450781feeb309f223dfb187
if [[ -z ${CLICK_RS_HEADER:-} || ! -f ${CLICK_RS_HEADER:-} ]]; then
    echo "CLICK_RS_HEADER must name the frozen click.h" >&2
    exit 1
fi
header=$CLICK_RS_HEADER
if [[ -z ${CLICK_RS_NATIVE_LIBRARY:-} || ! -f ${CLICK_RS_NATIVE_LIBRARY:-} ]]; then
    echo "CLICK_RS_NATIVE_LIBRARY must name the target-matching click-ffi artifact" >&2
    exit 1
fi
actual_header_hash=$(sha256sum "$header" | cut -d' ' -f1)
if [[ $actual_header_hash != "$expected_header_hash" ]]; then
    echo "click-ffi header hash mismatch" >&2
    exit 1
fi
mkdir -p "$output_dir"
output_dir=$(cd "$output_dir" && pwd)
staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT

archive_root="click-go-$version"
destination="$staging/$archive_root"
mkdir -p "$destination/cmd/demo" "$destination/include"

cp "$script_dir"/*.go "$destination/"
cp "$script_dir"/*.c "$destination/"
cp "$script_dir/go.mod" "$script_dir/README.md" "$script_dir/package-release.sh" "$destination/"
cp "$script_dir/cmd/demo/main.go" "$destination/cmd/demo/"
cp "$header" "$destination/include/"
cp "$repo_root/LICENSE" "$destination/"

archive="$output_dir/$archive_root.tar.gz"
tar --sort=name --mtime='@0' --owner=0 --group=0 --numeric-owner \
    -C "$staging" -czf "$archive" "$archive_root"
printf '%s\n' "$archive"
