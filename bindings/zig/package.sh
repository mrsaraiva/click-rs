#!/usr/bin/env sh
set -eu

package_root=$(cd -- "$(dirname -- "$0")" && pwd)
output=${1:-"$package_root/zig-out/click-zig-a1.tar.gz"}
mkdir -p "$(dirname -- "$output")"

tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner \
    -czf "$output" \
    -C "$package_root" \
    build.zig build.zig.zon README.md package.sh verify-native.sh \
    expected_symbols.txt src examples tests include LICENSE
