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

javac --release 11 -g:none -classpath "$android" -d "$tmp/platform" "$src"/hidden/android/app/*.java "$src"/hidden/android/content/*.java
javac --release 11 -g:none -classpath "$android:$tmp/platform" -d "$tmp" "$src/ProbeHandler.java" "$src/ProbeCursor.java" "$src/ProbeThread.java" "$src/ProbeActivityManager.java" "$src/ProbeApp.java" "$src/ProbeFactory.java" "$src/ProbeProvider.java" "$src/LibraryProvider.java" "$src/ProbeService.java" "$src/StartupProbe.java" "$src/ProbePackage.java" "$src/ProbeCallback.java"
"$tools/d8" --release --min-api 28 --lib "$android" --classpath "$tmp/platform" --output "$tmp" \
    "$tmp/org/droidvm/lifecycle/ProbeHandler.class" "$tmp/org/droidvm/lifecycle/ProbeHandler\$CallbackApp.class" \
    "$tmp/org/droidvm/lifecycle/StartupProbe\$Parent.class" "$tmp/org/droidvm/lifecycle/StartupProbe\$Child.class" \
    "$tmp/org/droidvm/library/Hidden.class" "$tmp/org/droidvm/lifecycle/StartupProbe\$Local.class" \
    "$tmp/org/droidvm/lifecycle/StartupProbe\$Throws.class" "$tmp/org/droidvm/lifecycle/StartupProbe\$NoDefault.class" "$tmp/org/droidvm/lifecycle/StartupProbe\$Private.class" \
    "$tmp/org/droidvm/lifecycle/StartupProbe.class" \
    "$tmp/org/droidvm/lifecycle/ProbeCallback.class" "$tmp/org/droidvm/lifecycle/ProbeCallback\$Listener.class" \
    "$tmp/org/droidvm/lifecycle/ProbePackage.class" \
    "$tmp/org/droidvm/lifecycle/ProbeCursor.class" \
    "$tmp/org/droidvm/lifecycle/ProbeThread.class" \
    "$tmp/org/droidvm/lifecycle/ProbeActivityManager\$ProbeReceiver.class" \
    "$tmp/org/droidvm/lifecycle/ProbeActivityManager.class" \
    "$tmp/org/droidvm/lifecycle/ProbeApp\$ProbeFrame.class" "$tmp/org/droidvm/lifecycle/ProbeApp\$LazyTarget.class" \
    "$tmp/org/droidvm/lifecycle/ProbeApp\$Hashed.class" "$tmp/org/droidvm/lifecycle/ProbeApp\$Named.class" "$tmp/org/droidvm/lifecycle/ProbeApp\$Inherited.class" \
    "$tmp/org/droidvm/lifecycle/ProbeApp\$Factory.class" \
    "$tmp/org/droidvm/lifecycle/ProbeApp\$Annotated.class" \
    "$tmp/org/droidvm/lifecycle/ProbeApp\$Inherits.class" \
    "$tmp/org/droidvm/lifecycle/ProbeApp\$Defaults.class" \
    "$tmp/org/droidvm/lifecycle/ProbeApp\$Invisible.class" \
    "$tmp/org/droidvm/lifecycle/ProbeApp\$NoRuntime.class" \
    "$tmp/org/droidvm/lifecycle/ProbeApp\$BaseProxy.class" \
    "$tmp/org/droidvm/lifecycle/ProbeApp\$OverridingProxy.class" \
    "$tmp/org/droidvm/lifecycle/ProbeApp\$Sequence.class" \
    "$tmp/org/droidvm/lifecycle/ProbeApp\$QueueApp.class" \
    "$tmp/org/droidvm/lifecycle/ProbeApp.class" "$tmp/org/droidvm/lifecycle/ProbeApp\$ProbeDatabase.class" \
    "$tmp/org/droidvm/lifecycle/ProbeFactory.class" "$tmp/org/droidvm/lifecycle/ProbeProvider.class" "$tmp/org/droidvm/library/LibraryProvider.class" \
    "$tmp/org/droidvm/lifecycle/ProbeService.class" "$tmp/org/droidvm/lifecycle/ProbeService\$Disabled.class"
"$tools/aapt2" compile --dir "$src/res" -o "$tmp/resources.zip"
# Keep the DEX entry independent of the wall clock and umask.
chmod 644 "$tmp/classes.dex"
touch -t 198001010000 "$tmp/classes.dex"

build_apk() {
    local name=$1 manifest=$2
    shift 2
    "$tools/aapt2" link -I "$android" --manifest "$manifest" -o "$tmp/$name.apk" "$@"
    (cd "$tmp" && zip -q -X -0 "$name.apk" classes.dex)
    "$tools/zipalign" 4 "$tmp/$name.apk" "$tmp/$name-aligned.apk"
    mv "$tmp/$name-aligned.apk" "$out/$name.apk"
}

build_apk lifecycle "$src/AndroidManifest.xml" "$tmp/resources.zip"
sed 's| android:label="@string/app_name"||' "$src/AndroidManifest.xml" > "$tmp/AndroidManifest.xml"
build_apk nores "$tmp/AndroidManifest.xml"
sed 's|<application |<application android:appComponentFactory=".ProbeFactory" |' "$src/AndroidManifest.xml" > "$tmp/AndroidManifest.xml"
build_apk factory "$tmp/AndroidManifest.xml" "$tmp/resources.zip"
build_apk provider "$src/ProviderManifest.xml" "$tmp/resources.zip"
sed 's| android:name=".ProbeApp"||;s| android:debuggable="false"||' "$src/AndroidManifest.xml" > "$tmp/AndroidManifest.xml"
build_apk default "$tmp/AndroidManifest.xml" "$tmp/resources.zip"
sed 's|android:targetSdkVersion="36"|android:targetSdkVersion="34"|' "$src/AndroidManifest.xml" > "$tmp/AndroidManifest.xml"
build_apk legacy "$tmp/AndroidManifest.xml" "$tmp/resources.zip"
sed 's| android:name=".ProbeApp"||;s| android:debuggable="false" />|><service android:name=".ProbeService" android:exported="false" /></application>|' "$src/AndroidManifest.xml" > "$tmp/AndroidManifest.xml"
build_apk service "$tmp/AndroidManifest.xml" "$tmp/resources.zip"
sed 's|<application |<application android:extractNativeLibs="true" |' "$src/AndroidManifest.xml" > "$tmp/AndroidManifest.xml"
build_apk native "$tmp/AndroidManifest.xml" "$tmp/resources.zip"
sed 's|android:name=".ProbeApp"|android:name=".StartupProbe"|' "$src/AndroidManifest.xml" > "$tmp/AndroidManifest.xml"
build_apk startup "$tmp/AndroidManifest.xml" "$tmp/resources.zip"
sed 's|android:versionCode="1"|android:versionCode="918" android:versionCodeMajor="7"|;s|android:versionName="1.0"|android:versionName="5.3-preview"|' "$src/AndroidManifest.xml" > "$tmp/AndroidManifest.xml"
build_apk package "$tmp/AndroidManifest.xml" "$tmp/resources.zip"
