#!/usr/bin/env bash
set -euo pipefail
export TZ=UTC

src=$(cd "$(dirname "$0")" && pwd)
sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:?Set ANDROID_HOME to your Android SDK directory}}
tools=$sdk/build-tools/36.0.0
android=$sdk/platforms/android-36/android.jar
out=$src/../../target/apks
mkdir -p "$out"
tmp=$(mktemp -d "$out/build.XXXXXXXX")
trap 'rm -r "$tmp"' EXIT

javac --release 11 -g:none -classpath "$android" -d "$tmp" "$src/ProbeApp.java"
"$tools/d8" --release --min-api 28 --lib "$android" --output "$tmp" \
    "$tmp/org/droidvm/lifecycle/ProbeApp.class"
"$tools/aapt2" compile --dir "$src/res" -o "$tmp/resources.zip"
"$tools/aapt2" link -I "$android" --manifest "$src/AndroidManifest.xml" -o "$tmp/base.apk" "$tmp/resources.zip"
# Keep the DEX entry independent of the wall clock and umask.
(
    cd "$tmp"
    chmod 644 classes.dex
    touch -t 198001010000 classes.dex
    zip -q -X -0 base.apk classes.dex
)
"$tools/zipalign" 4 "$tmp/base.apk" "$tmp/lifecycle.apk"
mv "$tmp/lifecycle.apk" "$out/lifecycle.apk"
