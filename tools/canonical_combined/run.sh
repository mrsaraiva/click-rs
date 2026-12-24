#!/usr/bin/env bash
set -euo pipefail

repo_root=$(cd "$(dirname "$0")/../.." && pwd)
if [[ -n ${CLICK_CANONICAL_EVIDENCE_DIR:-} ]]; then
    artifact_dir=$CLICK_CANONICAL_EVIDENCE_DIR
    if [[ -e $artifact_dir ]]; then
        echo "CLICK_CANONICAL_EVIDENCE_DIR must not already exist: $artifact_dir" >&2
        exit 2
    fi
    mkdir -p "$artifact_dir"
else
    artifact_dir=$(mktemp -d "${TMPDIR:-/tmp}/click-canonical-combined.XXXXXX")
    trap 'rm -rf "$artifact_dir"' EXIT
fi

python3 "$repo_root/tools/canonical_combined/source_scan.py" "$repo_root"

rust_manifest="$repo_root/tests/canonical_combined/rust/Cargo.toml"
cargo check --manifest-path "$rust_manifest"
cargo test --manifest-path "$rust_manifest"

run_rust() {
    local output=$1
    local mode=$2
    local run_id=$3
    local variant=${4:-}
    if [[ -n "$variant" ]]; then
        cargo run --quiet --manifest-path "$rust_manifest" -- "$mode" "$run_id" "$variant" > "$artifact_dir/$output.json"
    else
        cargo run --quiet --manifest-path "$rust_manifest" -- "$mode" "$run_id" > "$artifact_dir/$output.json"
    fi
}

run_rust rust-baseline-a full 01010101010101010101010101010101 baseline
run_rust rust-baseline-b full 02020202020202020202020202020202 baseline
run_rust rust-region full 03030303030303030303030303030303 region
run_rust rust-host full 04040404040404040404040404040404 host
run_rust rust-config full 05050505050505050505050505050505 config
run_rust rust-secret-a full 06060606060606060606060606060606 secret-a
run_rust rust-secret-b full 07070707070707070707070707070707 secret-b
run_rust rust-ffi-success ffi-success 08080808080808080808080808080808
run_rust rust-ffi-error ffi-error 09090909090909090909090909090909

if [[ -n ${CLICK_FFI_LIBRARY_DIR:-} ]]; then
    ffi_library_dir=$CLICK_FFI_LIBRARY_DIR
else
    cargo build --manifest-path "$repo_root/ffi/Cargo.toml"
    if [[ -z "${CARGO_TARGET_DIR:-}" ]]; then
        resolved_target="$repo_root/target"
    elif [[ "$CARGO_TARGET_DIR" = /* ]]; then
        resolved_target="$CARGO_TARGET_DIR"
    else
        resolved_target="$repo_root/$CARGO_TARGET_DIR"
    fi
    ffi_library_dir="$resolved_target/debug"
fi
[[ -f "$ffi_library_dir/libclick_ffi.so" ]]

cc -std=c11 -Wall -Wextra -Wpedantic -Werror -pthread \
    -I "$repo_root/ffi/include" "$repo_root/tests/canonical_combined/c/driver.c" \
    -L "$ffi_library_dir" -lclick_ffi -Wl,-rpath,"$ffi_library_dir" \
    -o "$artifact_dir/c-driver"
c++ -std=c++17 -Wall -Wextra -Wpedantic -Werror -pthread \
    -I "$repo_root/ffi/include" "$repo_root/tests/canonical_combined/cpp/driver.cpp" \
    -L "$ffi_library_dir" -lclick_ffi -Wl,-rpath,"$ffi_library_dir" \
    -o "$artifact_dir/cpp-driver"

"$artifact_dir/c-driver" success 10101010101010101010101010101010 > "$artifact_dir/c-success.json"
"$artifact_dir/c-driver" error 11111111111111111111111111111111 > "$artifact_dir/c-error.json"
"$artifact_dir/cpp-driver" success 12121212121212121212121212121212 > "$artifact_dir/cpp-success.json"
"$artifact_dir/cpp-driver" error 13131313131313131313131313131313 > "$artifact_dir/cpp-error.json"

if [[ ${CLICK_CANONICAL_SKIP_SANITIZERS:-0} != 1 ]]; then
    cc -std=c11 -Wall -Wextra -Wpedantic -Werror -pthread \
        -fsanitize=address,undefined -fno-omit-frame-pointer \
        -I "$repo_root/ffi/include" "$repo_root/tests/canonical_combined/c/driver.c" \
        -L "$ffi_library_dir" -lclick_ffi -Wl,-rpath,"$ffi_library_dir" \
        -o "$artifact_dir/c-driver-sanitized"
    c++ -std=c++17 -Wall -Wextra -Wpedantic -Werror -pthread \
        -fsanitize=address,undefined -fno-omit-frame-pointer \
        -I "$repo_root/ffi/include" "$repo_root/tests/canonical_combined/cpp/driver.cpp" \
        -L "$ffi_library_dir" -lclick_ffi -Wl,-rpath,"$ffi_library_dir" \
        -o "$artifact_dir/cpp-driver-sanitized"
    ASAN_OPTIONS=detect_leaks=1:halt_on_error=1 UBSAN_OPTIONS=halt_on_error=1 \
        "$artifact_dir/c-driver-sanitized" success 14141414141414141414141414141414 >/dev/null
    ASAN_OPTIONS=detect_leaks=1:halt_on_error=1 UBSAN_OPTIONS=halt_on_error=1 \
        "$artifact_dir/c-driver-sanitized" error 15151515151515151515151515151515 >/dev/null
    ASAN_OPTIONS=detect_leaks=1:halt_on_error=1 UBSAN_OPTIONS=halt_on_error=1 \
        "$artifact_dir/cpp-driver-sanitized" success 16161616161616161616161616161616 >/dev/null
    ASAN_OPTIONS=detect_leaks=1:halt_on_error=1 UBSAN_OPTIONS=halt_on_error=1 \
        "$artifact_dir/cpp-driver-sanitized" error 17171717171717171717171717171717 >/dev/null
fi

python3 "$repo_root/tools/canonical_combined/verify.py" \
    "$artifact_dir" "$repo_root/ffi/include/click.h" "$ffi_library_dir/libclick_ffi.so" \
    | tee "$artifact_dir/summary.tmp"
mv "$artifact_dir/summary.tmp" "$artifact_dir/summary.json"

evidence_files=(
    c-error.json c-success.json cpp-error.json cpp-success.json
    rust-baseline-a.json rust-baseline-b.json rust-config.json rust-ffi-error.json
    rust-ffi-success.json rust-host.json rust-region.json rust-secret-a.json
    rust-secret-b.json summary.json
)
python3 "$repo_root/tools/release/artifact_manifest.py" create \
    --root "$artifact_dir" --output "$artifact_dir/checksums.json" "${evidence_files[@]}"
python3 "$repo_root/tools/release/artifact_manifest.py" verify \
    --root "$artifact_dir" --manifest "$artifact_dir/checksums.json"

if [[ -n ${CLICK_CANONICAL_EVIDENCE_DIR:-} ]]; then
    echo "canonical evidence retained at $artifact_dir" >&2
fi
