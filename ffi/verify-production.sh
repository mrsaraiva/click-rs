#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
workspace_dir="$(cd -- "$script_dir/.." && pwd)"

if [[ "$(uname -s)" != "Linux" ]]; then
    echo "verify-production.sh currently proves only the Linux native candidate" >&2
    exit 1
fi

if [[ -z "${CARGO_TARGET_DIR:-}" ]]; then
    target_dir="$workspace_dir/target"
elif [[ "$CARGO_TARGET_DIR" = /* ]]; then
    target_dir="$CARGO_TARGET_DIR"
else
    target_dir="$workspace_dir/$CARGO_TARGET_DIR"
fi

(cd "$workspace_dir" && cargo build -p click-ffi --release)

candidate_dir="$target_dir/release"
shared_library="$candidate_dir/libclick_ffi.so"
static_library="$candidate_dir/libclick_ffi.a"
header="$script_dir/include/click.h"
expected_symbols="$script_dir/expected_symbols.txt"

test -f "$shared_library"
test -f "$static_library"

scratch="$(mktemp -d "${TMPDIR:-/tmp}/click-ffi-production.XXXXXX")"
trap 'rm -rf "$scratch"' EXIT

cc -std=c11 -Wall -Wextra -Wpedantic -Werror \
    -I "$script_dir/include" "$script_dir/tests/c_smoke.c" \
    -L "$candidate_dir" -lclick_ffi -Wl,-rpath,"$candidate_dir" \
    -o "$scratch/c_smoke"
env LD_LIBRARY_PATH="$candidate_dir" "$scratch/c_smoke"

c++ -std=c++17 -Wall -Wextra -Wpedantic -Werror \
    -I "$script_dir/include" "$script_dir/tests/cpp_smoke.cpp" \
    -L "$candidate_dir" -lclick_ffi -Wl,-rpath,"$candidate_dir" \
    -o "$scratch/cpp_smoke"
env LD_LIBRARY_PATH="$candidate_dir" "$scratch/cpp_smoke"

cc -std=c11 -Wall -Wextra -Wpedantic -Werror \
    -I "$script_dir/include" "$script_dir/tests/c_smoke.c" \
    "$static_library" -ldl -lpthread -lm \
    -o "$scratch/c_static_smoke"
if ldd "$scratch/c_static_smoke" | grep -q 'libclick_ffi'; then
    echo "C static smoke unexpectedly depends on libclick_ffi.so" >&2
    exit 1
fi
"$scratch/c_static_smoke"

c++ -std=c++17 -Wall -Wextra -Wpedantic -Werror \
    -I "$script_dir/include" "$script_dir/tests/cpp_smoke.cpp" \
    "$static_library" -ldl -lpthread -lm \
    -o "$scratch/cpp_static_smoke"
if ldd "$scratch/cpp_static_smoke" | grep -q 'libclick_ffi'; then
    echo "C++ static smoke unexpectedly depends on libclick_ffi.so" >&2
    exit 1
fi
"$scratch/cpp_static_smoke"

nm -D --defined-only "$shared_library" \
    | awk '$3 ~ /^click_/ {print $3}' \
    | sort -u > "$scratch/exported-symbols.txt"
sort -u "$expected_symbols" > "$scratch/expected-symbols.txt"
diff -u "$scratch/expected-symbols.txt" "$scratch/exported-symbols.txt"

cc -E -P -x c "$header" \
    | grep -Eo 'click_[A-Za-z0-9_]+' \
    | sort -u > "$scratch/header-symbols.txt"
diff -u "$scratch/expected-symbols.txt" "$scratch/header-symbols.txt"

shared_hash="$(sha256sum "$shared_library" | awk '{print $1}')"
static_hash="$(sha256sum "$static_library" | awk '{print $1}')"
header_hash="$(sha256sum "$header" | awk '{print $1}')"
symbol_count="$(wc -l < "$scratch/exported-symbols.txt" | tr -d ' ')"

echo "CLICK_FFI_RELEASE_SHARED=$shared_library"
echo "CLICK_FFI_RELEASE_SHARED_SHA256=$shared_hash"
echo "CLICK_FFI_RELEASE_STATIC=$static_library"
echo "CLICK_FFI_RELEASE_STATIC_SHA256=$static_hash"
echo "CLICK_FFI_HEADER=$header"
echo "CLICK_FFI_HEADER_SHA256=$header_hash"
echo "CLICK_FFI_EXPORTED_SYMBOL_COUNT=$symbol_count"
echo "CLICK_FFI_C11_SMOKE=PASS"
echo "CLICK_FFI_CPP17_SMOKE=PASS"
echo "CLICK_FFI_STATIC_C11_SMOKE=PASS"
echo "CLICK_FFI_STATIC_CPP17_SMOKE=PASS"
echo "CLICK_FFI_HEADER_SYMBOL_MATCH=PASS"
