# Application lifecycle fixture

Run `tests/apks/build.sh` from the repository root with Bash, Info-ZIP
`zip`, a JDK (tested with 21), and Android SDK Platform 36 and Build Tools
36.0.0. Set `ANDROID_HOME` or `ANDROID_SDK_ROOT` to the SDK directory.
The script creates the unsigned `target/apks/lifecycle.apk` for loading
directly into DroidVM. It requires neither Gradle nor a signing key.

The manifest selects `org.droidvm.lifecycle.ProbeApp` in the default
application process. During `attachBaseContext` the application reflects
on `android.app.ActivityThread.currentProcessName()` and stores the result
on the instance. This probe targets DroidVM's handling of a hidden API.
Devices enforcing non-SDK restrictions may reject that reflection.

Call `ProbeApp.publishedName()` with descriptor `()Ljava/lang/String;`
after attachment and again after `onCreate()` returns. Expect null on the
first call and `org.droidvm.lifecycle` on the second. The guest registers
itself for activity lifecycle callbacks before
writing the static field in `onCreate()`.

Run the host-side assertions after building the APK.

```sh
cargo test --locked -p droidvm-emu --test lifecycle -- --ignored
```

The test generates a temporary contract pinned to the APK and DEX digests
and binds the repository's generic device. No device or emulator is required.

The same build also produces `nores.apk`. Its manifest omits the label
and AAPT2 emits an empty table. Both APKs must publish the same process name.

`factory.apk` declares `ProbeFactory`, which calls the base loader factory
and inherits application construction. Its counter must record exactly one
loader selection. In the other two APKs it must stay at zero.

The probe records class initialization, construction, attachment and
`onCreate` as decimal digits 1 through 4 in execution order. The tests
expect 123 before the callback and 1234 after it. In `default.apk` the
manifest omits both the application class and the debuggable flag. The
framework application runs and the probe stays unconstructed.
