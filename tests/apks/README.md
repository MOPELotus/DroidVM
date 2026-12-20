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
itself twice, unregisters three times and checks that its own `equals`
ran exactly twice before publishing the field in `onCreate()`.

Run the host-side assertions after building the APK.
The string lookup test reads the application label through the guest Context.

```sh
tests/sqlite/build.sh
tests/apks/check-sdk36.sh
cargo test --locked -p droidvm-emu --lib -- --ignored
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

## SDK 36 framework resources

With Android SDK Platform 36 revision 2 installed, run
`tests/apks/check-sdk36.sh` to extract `resources.arsc` from the installed
`android.jar` using Info-ZIP `unzip`. The script runs the ignored
`sdk36_public_table` test and saves the validated table at
`target/android36-public-resources.arsc`. A different existing file is
preserved and the script reports a conflict. Keep SDK files out of Git.

The test pins the original fixture (14,628 entries) and the table from
[Google's Platform 36 revision 2 archive](https://dl.google.com/android/repository/platform-36_r02.zip)
(14,778 entries) by SHA-256. Both must resolve the same staged alias and
localized OK strings. To test a separate file without installing it, run

```sh
DROIDVM_TEST_SDK36_ARSC=/absolute/path/to/resources.arsc \
    cargo test --locked -p droidvm-apk --lib resources::framework::sdk36_public_table -- --ignored --exact
```

The lifecycle probe changes the source array after calling
`Arrays.asList(...).toArray()` and checks the view and snapshot separately.
The SDK 36 target expects an Object array. The same DEX in `legacy.apk`
targets SDK 34 and expects a String array.

A separate host test mounts UTF-8 text in the guest and calls
`ProbeApp.readGuestLines()`. A four-byte scalar crosses the decoder buffer
boundary. The test also exercises CRLF, an empty line, EOF, repeated close
and an attempted read after close.

The preference probes use the guest writable preferences directory.
`stagePreferences()` checks that two editors keep their edits private.
`commitPreferences()` makes two synchronous writes. `applyPreferences()`
reads its change immediately, before the host advances the guest queue
with `Engine::drain_guest_preference_writes()`. The integration tests
inspect the XML and backup paths through the guest filesystem.

`ProbeApp.detachedProvider()` constructs a provider directly and checks
that it has no context and has not received `onCreate()`. The test checks
the native allocation for its local Binder. The manifest does not register
this provider.

The factory fixture counts calls to `instantiateProvider` separately from
loader selection. The integration test requests two provider instances
through each package factory and checks that construction leaves the
application callback pending.

`ProbeApp.attachProbe()` invokes the provider override twice. Both
calls delegate to the framework. Only the first runs `onCreate()`.
This test sets an explicit release build and an absent AppOps service.

The selected factory constructs `org.droidvm.library.LibraryProvider`
from the same APK. Its binary name lies outside the application package.

`provider.apk` uses a custom factory and one enabled library provider.
Its callback receives the published application before the application's
own `onCreate()`. It queries its component and both authorities, checks
the metadata flag and verifies that the disabled provider stays hidden.
Only the first authority of a syncable provider retains syncability.
The second lookup uses an explicit guest user ID of zero.

The provider reads a compiled XML resource by metadata key and by resource
ID. Two independent parsers share the cached tag name. Closing one must
leave the other able to read attributes, end tags and document boundaries.

The provider callback also queries a service declared in a private worker
process. It checks the inherited component fields, permission, stop flag,
combined foreground service types and optional metadata. A disabled service
must raise `NameNotFoundException` for a default lookup. Neither service starts.

Two storage probes use writable guest mounts. One resolves a missing child
beneath the application cache directory. The other commits the minimum
signed long and checks both the DEX return value and the stored XML.

The theme probe checks that the application receives the same theme on
repeated requests. It reads colorPrimary first as a reference and then as
a color, which the host compares with the SDK 36 framework table.

The foreground service probe catches guest exceptions for null, empty and
action-only intents. All three cases fail before a system service request.

The Binder probe compares a token with an attached local interface. It
checks descriptor and owner identity through both Binder and IBinder, then
clears the token's attachment. The host places the application's local
Binder in the guest service cache and looks it up with an equal string.

The TextPaint probe sets a text size, checks that a negative update is
ignored and reads a second instance through its Paint base type. It checks
object state only and does not measure glyphs or render text.

The SQLite probe catches the exception and checks the message for schema
version zero. It constructs two helpers under each concurrent-open flag
setting without opening the database. A separate call checks the path of
probe.db. The host verifies mode 0771 on a newly created databases
directory, preservation of mode 0700 on a seeded one and no database file.

The thread probe starts one Java worker. The host checks that a zero budget
leaves it queued and a budget of one runs it once. The guest checks the
worker's identity and liveness, the restored parent identity and rejection
of a second start both before and after the worker exits.

`ProbeCursor` opens in-memory databases through `SQLiteOpenHelper` using
the guest ARM64 SQLite library. Its Java checks exercise empty and ordered
results, cursor positioning and closure, all five SQLite storage classes,
and reuse of the same database after a failed query. The binding checks
also cover repeated numbered parameters, a missing value, and a caller
mutating its array after `rawQuery` returns. Each probe returns zero on
success or the number of the failed check.

The `execSQL(String, Object[])` probe writes integer, boolean, blob,
double, text and null values and reads them back through a cursor. It
checks argument errors before retrying, verifies that missing arguments
bind as SQL NULL and confirms that closing the statement leaves the
caller's object array intact.

The lock probe obtains the same read and write views through the class and
its interface. It checks downgrade, failed upgrade, and unmatched unlock.

## Native library loading

The lifecycle test `system_load_library_uses_the_installed_apk_once`
also needs Android NDK 28.2.13676358 under `ANDROID_HOME` or
`DROIDVM_TEST_CLANG` pointing to an Android NDK Clang executable.
It packages an ARM64 library in a temporary copy of `native.apk` and
calls `System.loadLibrary("probe.v1")` twice through DEX. The constructor
appends 1 and `JNI_OnLoad` appends 2 to a trace. The value stays at 12
after the second call.

The test `native_library_calls_host_handles_without_concrete_subclasses`
builds `callback.c` with the same NDK. Its `JNI_OnLoad` registers native
methods on `ProbeCallback`. The library calls an abstract class and an
interface for which the APK supplies no concrete implementations.
The host supplies the receiver handles and the answers for `answer()I`.
A call to `missing()I` must identify the missing owner and signature.
The library also checks the concrete DEX overrides of `hashCode`,
`equals` and `toString` on the abstract class.

## Service lookup and private field access during startup

The startup fixture resolves the activity manager during attachment. In
`onCreate` it reads the private field, checks that the same manager is
cached after publication, then clears and restores it using reflection.
Use the example guest profile with its explicit activity cache slot.

```sh
apk=target/apks/startup.apk
cargo run --locked -p droidvm-emu --example launch_apk -- \
  "$apk" "$(sha256sum "$apk" | cut -d' ' -f1)" org.droidvm.lifecycle \
  device/device.json crates/droidvm-emu/examples/launch_guest.json
```

Expect both `Application.onCreate returned` and a zero exit status.

The startup fixture also has two independent DEX probes. The lifecycle
tests run them with explicit guest inputs, including a named time zone
and a read-only keystore alias. They check date parsing across the Unix
epoch, integer formatting, SHA-256, HMAC, AES-GCM, keystore lookup and
Ed25519 provider selection. The library tests verify signatures and
compare full algorithm outputs against known answers.

```sh
cargo test --locked -p droidvm-emu --test lifecycle -- --ignored \
  dex_formats_dates dex_uses_guest_security_providers
```
