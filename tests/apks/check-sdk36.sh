#!/usr/bin/env bash
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:?Set ANDROID_HOME to your Android SDK directory}}
jar=$sdk/platforms/android-36/android.jar
out=$root/target/android36-public-resources.arsc
mkdir -p "$root/target"
tmp=$(mktemp "$root/target/sdk36.XXXXXXXX")
trap 'rm "$tmp"' EXIT

unzip -p "$jar" resources.arsc > "$tmp"
cd "$root"
DROIDVM_TEST_SDK36_ARSC="$tmp" cargo test --locked -p droidvm-apk --lib \
    resources::framework::sdk36_public_table -- --ignored --exact

# Publish only the verified bytes, retaining a different local fixture.
if [[ -e "$out" ]]; then
    if ! cmp -s "$tmp" "$out"; then
        echo "Existing framework table differs, keeping $out" >&2
        exit 1
    fi
else
    ln "$tmp" "$out"
fi
