#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 2 ]]; then
    echo "usage: $0 <version> <output-dir>" >&2
    exit 2
fi

version=$1
output_dir=$2
script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repository_root=$(cd -- "$script_dir/../.." && pwd)
project="$script_dir/src/ClickRs/ClickRs.csproj"
expected_header_hash=0d1573d15426de95682b0b0206b9453f3cac5c73f450781feeb309f223dfb187

if [[ ! $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "version must be a stable SemVer triplet" >&2
    exit 2
fi
if [[ -z ${CLICK_RS_NATIVE_LIBRARY:-} || ! -f ${CLICK_RS_NATIVE_LIBRARY:-} ]]; then
    echo "CLICK_RS_NATIVE_LIBRARY must name the target-matching click-ffi shared library" >&2
    exit 2
fi

managed_version=$(sed -n 's:.*<Version>\([^<]*\)</Version>.*:\1:p' "$script_dir/Directory.Build.props")
ffi_version=$(sed -n '0,/^version = /s/^version = "\([^"]*\)"/\1/p' "$repository_root/ffi/Cargo.toml")
if [[ -z ${CLICK_RS_FROZEN_HEADER:-} || ! -f ${CLICK_RS_FROZEN_HEADER:-} ]]; then
    echo "CLICK_RS_FROZEN_HEADER must name the immutable A1 click.h" >&2
    exit 2
fi
header_hash=$(sha256sum "$CLICK_RS_FROZEN_HEADER" | cut -d' ' -f1)
for observed in "$managed_version" "$ffi_version"; do
    if [[ $observed != "$version" ]]; then
        echo "version drift: requested $version but observed $observed" >&2
        exit 1
    fi
done
if [[ $header_hash != "$expected_header_hash" ]]; then
    echo "header drift: expected $expected_header_hash but observed $header_hash" >&2
    exit 1
fi

mkdir -p -- "$output_dir"
output_dir=$(cd -- "$output_dir" && pwd)
find "$output_dir" -maxdepth 1 -type f \( -name 'ClickRs.Native.*.nupkg' -o -name 'ClickRs.Native.*.snupkg' \) -delete
export SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-315532800}
dotnet pack "$project" \
    --configuration Release \
    --no-restore \
    --output "$output_dir" \
    -p:PackageVersion="$version" \
    -p:ContinuousIntegrationBuild=true

package="$output_dir/ClickRs.Native.$version.nupkg"
test -f "$package"

normalize_dir=$(mktemp -d)
consumer_dir=$(mktemp -d)
trap 'rm -rf -- "$normalize_dir" "$consumer_dir"' EXIT
unzip -q "$package" -d "$normalize_dir"
core_dir="$normalize_dir/package/services/metadata/core-properties"
core_file=$(find "$core_dir" -maxdepth 1 -type f -name '*.psmdcp' -print -quit)
mv -- "$core_file" "$core_dir/clickrs.psmdcp"
sed -E -i \
    -e 's#Target="/package/services/metadata/core-properties/[^"]+"#Target="/package/services/metadata/core-properties/clickrs.psmdcp"#' \
    -e '/manifest/ s#Id="R[0-9A-F]+"#Id="CLICKRS_MANIFEST"#' \
    -e '/metadata\/core-properties/ s#Id="R[0-9A-F]+"#Id="CLICKRS_METADATA"#' \
    "$normalize_dir/_rels/.rels"
find "$normalize_dir" -type f -exec touch -d "@$SOURCE_DATE_EPOCH" {} +
normalized="$normalize_dir/normalized.nupkg"
(
    cd "$normalize_dir"
    find . -type f ! -name normalized.nupkg -printf '%P\0' \
        | LC_ALL=C sort -z \
        | xargs -0 zip -X -q "$normalized"
)
mv -- "$normalized" "$package"

contents=$(unzip -Z1 "$package")
for required in \
    "lib/net10.0/ClickRs.dll" \
    "lib/net10.0/ClickRs.xml" \
    "README.md" \
    "LICENSE"; do
    if ! grep -Fxq "$required" <<<"$contents"; then
        echo "package is missing $required" >&2
        exit 1
    fi
done
if grep -E '(^|/)(runtimes|native)/|\.(so|dylib|dll)$' <<<"$contents" | grep -vF 'lib/net10.0/ClickRs.dll' >/dev/null; then
    echo "managed package must not contain native runtime assets" >&2
    exit 1
fi

cp -- "$script_dir/tests/package-consumer/PackageConsumer.csproj" "$consumer_dir/"
cp -- "$script_dir/tests/package-consumer/Program.cs" "$consumer_dir/"
cp -- "$script_dir/tests/package-consumer/packages.lock.json" "$consumer_dir/"
mkdir -p -- "$consumer_dir/sentinel-bin" "$consumer_dir/nuget-packages" "$consumer_dir/dotnet-home"
printf '#!/bin/sh\ntouch %q\nexit 97\n' "$consumer_dir/cargo-called" >"$consumer_dir/sentinel-bin/cargo"
chmod +x "$consumer_dir/sentinel-bin/cargo"
(
    cd "$consumer_dir"
    export PATH="$consumer_dir/sentinel-bin:$PATH"
    export NUGET_PACKAGES="$consumer_dir/nuget-packages"
    export DOTNET_CLI_HOME="$consumer_dir/dotnet-home"
    dotnet restore PackageConsumer.csproj --locked-mode --no-cache --source "$output_dir"
    dotnet build PackageConsumer.csproj --configuration Release --no-restore
    consumer_output=$(dotnet run --project PackageConsumer.csproj --configuration Release --no-build --no-restore)
    if [[ $consumer_output != 'Completed:91:package' ]]; then
        echo "extracted package consumer output mismatch: $consumer_output" >&2
        exit 1
    fi
)
if [[ -e $consumer_dir/cargo-called ]]; then
    echo "C# package restore/build/load unexpectedly invoked Cargo" >&2
    exit 1
fi

printf '%s\n' "$package"
