# SQLite on guest ARM64

From the repository root on Linux, set ANDROID_HOME to an SDK with NDK
28.2.13676358 or set DROIDVM_TEST_CLANG to an Android NDK clang executable.

```sh
tests/sqlite/build.sh
cargo test --locked -p droidvm-emu --test sqlite -- --ignored
```

The script downloads the Android 16 r1 SQLite 3.44.3 amalgamation into
`target/sqlite`, checks both SHA-256 digests and compiles a guest library.
It reuses verified sources on subsequent runs. For offline builds, put
`sqlite3.c` and `sqlite3.h` from the pinned revision there first.

The test loads the library into two separate engines. Each guest commits
two inserts, rolls back a delete, and reads the sum and its own clock
through SQL. The fixture uses the in-memory pager, refuses file opens,
and omits WAL, local time, extension loading and threading. It exercises
native execution independently of the Java SQLite framework.
