// Android 16 external/sqlite/android/sqlite3_android.cpp:35,169–216,564–576
// SHA-256 e5ca750bf21f06e98873866d21908a2717f4f3bc30b361345252d26556706092.
// Compiled into an AArch64 guest ELF only. getenv and unlink use guest state.
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include "sqlite3.h"

static int storage_prefix(const char *path) {
    const char *root = getenv("EXTERNAL_STORAGE");
    if (root && strncmp(root, path, strlen(root)) == 0) return 1;

    // AOSP compares byte prefixes, without requiring a path separator.
    // It tests a leading empty segment but skips consecutive delimiters.
    const char *entry = getenv("SECONDARY_STORAGE");
    while (entry && *entry) {
        const char *sep = strchr(entry, ':');
        size_t len = sep ? (size_t)(sep - entry) : strlen(entry);
        if (strncmp(entry, path, len) == 0) return 1;
        entry += len;
        while (*entry == ':') ++entry;
    }
    return 0;
}

static void delete_file(sqlite3_context *ctx, int argc, sqlite3_value **argv) {
    if (argc != 1) {
        sqlite3_result_int(ctx, 0);
        return;
    }
    const char *path = (const char *)sqlite3_value_text(argv[0]);
    if (!path || strstr(path, "/../") || !storage_prefix(path)) {
        sqlite3_result_null(ctx);
        return;
    }
    sqlite3_result_int(ctx, unlink(path) != -1);
}

int guest_register_files(sqlite3 *db) {
    // ENABLE_ANDROID_LOG is 0. This build does not define _LOG.
    return sqlite3_create_function(db, "_DELETE_FILE", 1, SQLITE_UTF8, NULL,
                                   delete_file, NULL, NULL);
}
