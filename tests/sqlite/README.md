# SQLite on guest ARM64

From the repository root on Linux, set ANDROID_HOME to an SDK with NDK
28.2.13676358 or set DROIDVM_TEST_CLANG to an Android NDK clang executable.

```sh
tests/sqlite/build.sh
cargo test --locked -p droidvm-emu --test sqlite --test sqlite_files --test sqlite_journal -- --ignored
cargo test --locked -p droidvm-emu --lib -- --ignored sqlite:: registered_guest_open sqlite_connection:: --skip disk_applies_framework_defaults
```

The script downloads the Android 16 r1 SQLite 3.44.3 amalgamation into
`target/sqlite`, checks both SHA-256 digests and builds two ARM64 libraries.
It reuses verified sources on subsequent runs. For offline builds, put
`sqlite3.c` and `sqlite3.h` from the pinned revision there first.

The test runs SQLite inside two engines with different guest clocks. It
commits inserts, rolls back a delete and checks the sum and SQL timestamp
in both an in-memory database and a file on a volatile guest mount. It then
closes the connection, reopens the file read-only, checks the saved sum
and inspects the SQLite header through the guest filesystem.

The VFS permits one open main database per library. The journal probe
uses DELETE and TRUNCATE modes, NORMAL and FULL synchronization, and a copy of the
database made after uncommitted pages were flushed. Reopening that copy
with the hot journal restores the committed data. The mount is volatile.
Synchronization provides no power-loss durability. WAL, local time,
extension loading and threading are outside this test.

Run `tests/sqlite/verify-unicode.sh` after the build to compare the
printable ASCII subset of UNICODE with ICU4J 76.1 for en and en-US.
It uses JDK 11+ and a host C compiler for the comparison. Set
`DROIDVM_ICU4J` to a local copy of the pinned JAR to run offline.

For the full library suite including framework defaults, also install the
Android 36 SDK, run `tests/apks/check-sdk36.sh` and then run
`cargo test --locked -p droidvm-emu --lib -- --ignored`.
