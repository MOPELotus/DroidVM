# SQLite on guest ARM64

From the repository root on Linux, set ANDROID_HOME to an SDK with NDK
28.2.13676358 or set DROIDVM_TEST_CLANG to an Android NDK clang executable.

```sh
tests/sqlite/build.sh
cargo test --locked -p droidvm-emu --test sqlite --test sqlite_files -- --ignored
cargo test --locked -p droidvm-emu --lib -- --ignored sqlite::tests::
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

The fixture allows a single open main file. It uses an in-memory journal
and explicitly disables synchronous writes. A sync request fails. WAL,
durability across processes, local time, extension loading and threading
are outside this test. The native probe runs independently of the Java API.

The build emits `sqlprobe.so` for the transaction test and
`libdroidvm_sqlite.so` for guest connections. Both use the same VFS.
