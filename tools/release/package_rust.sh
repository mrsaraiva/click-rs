#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 1 ]]; then
    echo "usage: $0 OUTPUT_DIRECTORY" >&2
    exit 2
fi

repo_root=$(cd "$(dirname "$0")/../.." && pwd)
output_dir=$1
if [[ -e $output_dir ]]; then
    echo "output directory must not already exist: $output_dir" >&2
    exit 2
fi

version=$(cargo metadata --manifest-path "$repo_root/Cargo.toml" --no-deps --format-version 1 \
    | python3 -c 'import json, sys; print(next(package["version"] for package in json.load(sys.stdin)["packages"] if package["name"] == "click-rs"))')
source_archive="$repo_root/target/package/click-rs-$version.crate"

cargo package --manifest-path "$repo_root/Cargo.toml" -p click-rs --locked
if [[ ! -f $source_archive ]]; then
    echo "cargo package did not produce $source_archive" >&2
    exit 1
fi

mkdir "$output_dir"
output_dir=$(cd "$output_dir" && pwd)
archive_name=${source_archive##*/}
install -m 0644 "$source_archive" "$output_dir/$archive_name"
python3 "$repo_root/tools/release/artifact_manifest.py" create \
    --root "$output_dir" --output "$output_dir/checksums.json" "$archive_name"
python3 "$repo_root/tools/release/artifact_manifest.py" verify \
    --root "$output_dir" --manifest "$output_dir/checksums.json"
printf '%s\n' "$output_dir/$archive_name"
