# DroidVM

A Rust Android runtime: parse APKs, execute ARM64 native libraries under Unicorn,
run Dalvik bytecode in a self-written DEX interpreter, and implement the
`android.*` / `java.*` framework classes in Rust. Headless, no JVM.

```
crates/droidvm-apk   APK, DEX and resources.arsc parsing
crates/droidvm-fs    virtual file system
crates/droidvm-emu   ARM64 emulation core, DEX interpreter, JNI, framework classes
profiles/android-36  AOSP class shapes (public data, used to build bootstrap classes)
vendor/              vendored unicorn-engine-sys 2.1.5
```

**Read [CONTRACT.md](CONTRACT.md) before writing code.** It defines the data model,
the host entry points, and three non-negotiable rules (fail-closed, explicit inputs,
no fabricated results). Violations are defects, not design choices.

## Current state

The native runtime loads ARM64 ELF libraries, manages guest memory and
threads, and handles a subset of bionic, syscalls, and virtual files.
Unsupported imports and system calls stop execution.

The Java runtime interprets DEX, initializes classes and fields, dispatches
JNI calls and reflects over application classes. Android 16 profiles describe
the framework classes, including their inheritance and field layouts.
Individual methods and constructors need executable implementations too.

The lifecycle fixtures exercise application factories, attachBaseContext,
local provider callbacks and Application.onCreate. They also check resources,
preferences, database paths, local Binder interfaces and TextPaint state.
Several external APKs have returned from Application.onCreate with local
providers enabled. Other startup paths still need system services or
additional Java methods. A returned callback does not imply an Activity
was launched or a frame rendered.

See [the fixture instructions](tests/apks/README.md) and CONTRACT.md §3.6.
Other known gaps are listed in CONTRACT.md §8.

## Design

Three rules shape everything:

- **Fail closed.** Anything unimplemented returns an error. Never a silent null,
  zero or empty stub. A missing field is an error, not a default.
- **Explicit inputs.** Clocks, timezone, Locale, UID, android_id, storage paths,
  memory, CPU and every other environment value are supplied by the caller
  through `configure_*`. Nothing is read from the host and nothing is hardcoded.
- **No fabricated results.** A dependency that cannot be really implemented fails
  explicitly. Host callbacks must be registered by the caller; an unregistered
  signature keeps failing.

The three random sources stay independent: Java `Random` (48-bit LCG), libc
`rand` (bionic NetBSD TYPE_3, seed-1) and `/dev/urandom` (host OS entropy).

## Build

Rust 1.88 or newer is required. CI checks the locked workspace and all targets
with Rust 1.88.0, alongside the full stable-toolchain checks below.

```sh
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```

`droidvm-emu` depends on `unicorn-engine-sys`, which builds QEMU through CMake.
On Windows GNU targets a small `build.rs` passes
`-Wl,--allow-multiple-definition`, because the bundled static library carries its
own winpthreads that collide with the ones `std` links.

## Run an APK through Application.onCreate

For the local probe, build the fixtures first. The command below computes
the digest of the APK just built from this checkout.

```sh
tests/apks/build.sh
apk=target/apks/factory.apk
cargo run --locked -p droidvm-emu --example launch_apk -- \
  "$apk" "$(sha256sum "$apk" | cut -d' ' -f1)" org.droidvm.lifecycle \
  device/device.json crates/droidvm-emu/examples/launch_guest.json
```

For an external APK, supply its expected SHA-256 and manifest package.
The [guest configuration](crates/droidvm-emu/examples/launch_guest.json)
describes a single internal installation with an empty system library
directory and writable shared_prefs, databases and cache directories. It sets guest
clocks, locale, paths and Java startup values.
`{package}` expands in the installation paths, empty and writable directories and
Java application class path. The example reports the failing step and
exits with an error if the runtime encounters an unsupported operation.
The supplied profile runs local provider callbacks after the application
is published and before its own callback. It models a release build with
no AppOps service. To measure only the application callback, set
`provider_callbacks` to `false`. The example does not publish providers
to a system process or serve remote requests.

For an APK with explicit `android:extractNativeLibs="true"`, set
`apk_library_dir` to a guest directory such as
`/data/app/{package}/lib/arm64` to enable `System.loadLibrary`. The example
mounts verified ARM64 entries read-only and enables JNI loading for the
primary class loader. Omit the key to leave managed native loading disabled.
The guest loader cannot search host directories.

The example prints `Application.onCreate returned` before it runs pending
Java threads (up to 32) and drains guest preference writes. Check the exit
status as well as the callback line. Activity launch and display output
are outside this check.

The optional `application_gid` sets the primary guest group independently of
`application_uid`. The process has no set-ID transitions, so `getresuid` and
`getresgid` each publish the configured ID in all three output slots.

Set `activity_cache_index` to a free service cache slot to enable
`getSystemService("activity")`. The manager is cached per context. Its
construction requires IPC cache flags and does not connect to a remote
activity service.

The guest profile must specify exactly one time zone. Use `"timezone_seconds": 0`
for fixed UTC or replace that field with `"timezone_name": "America/New_York"`
for date-dependent IANA rules. An unknown profile zone fails configuration.
The guest clock and `format_locale` are independent settings.

### Local launcher subscriptions

To let an application register a `LauncherApps.Callback`, merge these
fields into the example guest configuration. The three service slots
then hold LauncherApps (0), the missing AppOps service (1) and
UserManager (2).

```json
{
  "launcher_apps_cache_index": 0,
  "user_manager_cache_index": 2,
  "detached_cached_binders": ["user"],
  "uncached_broadcast_registry": {
    "require_explicit_export": true,
    "all_user_sticky_actions": [],
    "current_user_sticky_actions": [],
    "local_launcher_service": {
      "package_restart_query_disabled_by_default": false
    }
  }
}
```

This models a single installed package with no matching sticky broadcasts.
The local service checks the caller and registers the listener. The
example prints the number of registered launcher listeners. Event delivery
and remote Binder transactions are outside this path.

Keep `launcherapps` out of `detached_cached_binders` when using the local
service. The detached `user` entry supplies a Binder identity for constructing
UserManager. Set `package_restart_query_disabled_by_default` to `true` to
omit the package restart query filter.

### Database and storage inputs

For APKs that open databases, build the [ARM64 SQLite library](tests/sqlite/README.md)
and append `--sqlite-library target/sqlite/libdroidvm_sqlite.so SHA256` to
the launch command after any `--framework-arsc` option. Replace `SHA256`
with the expected digest of the guest library. To check a local build, run
`sha256sum target/sqlite/libdroidvm_sqlite.so`.

To model guest storage, add `filesystem_statistics` to the guest JSON.
Each absolute mount path takes a complete set of
[statfs values](crates/droidvm-emu/src/syscall/statfs.rs). SQLite reads
`fragment_size` for `/data` when configuring a writable file database.
For example, a simulated 4 GiB volume with 4 KiB fragments can use

```json
{
  "filesystem_statistics": {
    "/data": {
      "magic": 61267, "block_size": 4096, "blocks": 1048576,
      "free_blocks": 524288, "available_blocks": 500000,
      "files": 262144, "free_files": 196608, "name_length": 255,
      "fragment_size": 4096, "flags": 0
    }
  }
}
```

To model a primary volume, set `primary_storage_path` to an absolute guest
path such as `/storage/emulated/0`. Add the same path to
`writable_directories` if the guest needs a writable mount.

## Verification

The [ARM64 SQLite probe](tests/sqlite/README.md) checks native SQL transactions
and the guest clock with the pinned Android 16 SQLite source.

The preferred check is differential: generate expected values with a real JDK on
the build host and hardcode them into Rust tests. No `jni` crate, no production
code changes. This has already validated `Random`, `StringBuilder.reverse`,
`ConcurrentHashMap` and `Base64` with zero discrepancies.

Every implemented semantic should cite the AOSP file and line it came from.

## License

MIT OR Apache-2.0. The vendored `unicorn-engine-sys` keeps its own license files.
