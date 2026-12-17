#!/usr/bin/env bash
# Build the Android 16 SQLite amalgamation as a guest ELF, never a host library.
set -euo pipefail
cd "$(dirname "$0")/../.."
out=target/sqlite
mkdir -p "$out"
if [[ -n "${DROIDVM_TEST_CLANG:-}" ]]; then
    clang=$DROIDVM_TEST_CLANG
else
    clang="$ANDROID_HOME/ndk/28.2.13676358/toolchains/llvm/prebuilt/linux-x86_64/bin/clang"
fi
url=https://android.googlesource.com/platform/external/sqlite/+/android-16.0.0_r1/dist/sqlite-autoconf-3440300
work=$(mktemp -d "$out/build.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
source_file() {
    local file=$1 digest=$2
    if ! echo "$digest  $out/$file" | sha256sum --check --status 2>/dev/null; then
        curl --retry 4 --retry-all-errors --max-time 120 -fsSL "$url/$file?format=TEXT" |
            base64 --decode >"$work/$file"
        echo "$digest  $work/$file" | sha256sum --check
        mv "$work/$file" "$out/$file"
    fi
}
source_file sqlite3.c f191da49b70e8c5d4fcb6140fd1458462bddc6b5aa0e385f58704dc341fb94a8
source_file sqlite3.h b68bd370cce54abbeb822d3f05423064688ca091c438c5a4ec4fc8f31c026794

# Selected Android flags from dist/Android.bp:53–74. Single-thread fixture
# with a self-contained VFS and no dlopen or process timezone access.
# Keep wal_autocheckpoint available. The VFS rejects WAL journal mode.
"$clang" --target=aarch64-linux-android35 -O1 -fPIC -fvisibility=hidden \
    -ffunction-sections -fdata-sections -c \
    -DSQLITE_OS_OTHER=1 -DSQLITE_THREADSAFE=0 -DSQLITE_TEMP_STORE=3 \
    -DSQLITE_OMIT_LOAD_EXTENSION -DSQLITE_OMIT_LOCALTIME \
    -DSQLITE_OMIT_SHARED_CACHE -DSQLITE_OMIT_DEPRECATED -DSQLITE_SECURE_DELETE \
    -DSQLITE_DEFAULT_AUTOVACUUM=1 -DSQLITE_POWERSAFE_OVERWRITE=1 \
    -DSQLITE_DEFAULT_JOURNAL_SIZE_LIMIT=1048576 -DSQLITE_DEFAULT_LEGACY_ALTER_TABLE \
    -DSQLITE_ALLOW_ROWID_IN_VIEW -DSQLITE_OMIT_COMPILEOPTION_DIAGS \
    -DSQLITE_OMIT_BUILTIN_TEST "$out/sqlite3.c" -o "$work/sqlite3.o"
link_guest() {
    local name=$1 source=$2
    shift 2
    "$clang" --target=aarch64-linux-android35 -O1 -fPIC -fvisibility=hidden -nostartfiles -shared \
        -Wl,--gc-sections,-soname,"$name",-z,max-page-size=4096 -I"$out" \
        "$source" "$@" tests/sqlite/guest.c "$work/sqlite3.o" -o "$work/$name"
    mv "$work/$name" "$out/$name"
}
android=(tests/sqlite/{android,files,phone,unicode}.c)
link_guest sqlprobe.so tests/sqlite/probe.c "${android[@]}" tests/sqlite/{phone,unicode}_probe.c
link_guest libdroidvm_sqlite.so tests/sqlite/connection.c "${android[@]}" tests/sqlite/statement.c
link_guest fileprobe.so tests/sqlite/files_probe.c tests/sqlite/files.c
link_guest journalprobe.so tests/sqlite/journal_probe.c
