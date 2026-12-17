// Android 16 android_database_SQLiteConnection.cpp:54,69–75,115–186.
// The returned handle is a guest sqlite3* with Android SQL functions.
#include <stddef.h>
#include "sqlite3.h"
#define PUBLIC __attribute__((visibility("default")))

int guest_register_android(sqlite3 *);

PUBLIC int droidvm_sqlite_open_v1(const char *path, unsigned flags,
                                 int size, int count, sqlite3 **out) {
    *out = NULL;
    int mode = (flags & 0x10000000) ? SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE :
               (flags & 1) ? SQLITE_OPEN_READONLY : SQLITE_OPEN_READWRITE;
    sqlite3 *db = NULL;
    int rc = sqlite3_open_v2(path, &db, mode, "guest");
    if (rc == SQLITE_OK && size >= 0 && count >= 0)
        rc = sqlite3_db_config(db, SQLITE_DBCONFIG_LOOKASIDE, NULL, size, count);
    if (rc == SQLITE_OK && (flags & 0x20))
        rc = sqlite3_db_config(db, SQLITE_DBCONFIG_DQS_DDL, 0, (int *)NULL);
    if (rc == SQLITE_OK && (flags & 0x20))
        rc = sqlite3_db_config(db, SQLITE_DBCONFIG_DQS_DML, 0, (int *)NULL);
    if (rc == SQLITE_OK && (mode & SQLITE_OPEN_READWRITE) && sqlite3_db_readonly(db, NULL))
        rc = SQLITE_READONLY;
    if (rc == SQLITE_OK) rc = sqlite3_busy_timeout(db, 2500);
    if (rc == SQLITE_OK) rc = guest_register_android(db);
    if (rc == SQLITE_OK) *out = db;
    else sqlite3_close(db);
    return rc;
}

PUBLIC int droidvm_sqlite_close_v1(sqlite3 *db) {
    return sqlite3_close(db);
}

// VM failure during open: the unpublished connection has no clients.
// Normal SQLiteConnection.close always calls droidvm_sqlite_close_v1.
PUBLIC int droidvm_sqlite_abort_open_v1(sqlite3 *db) {
    sqlite3_stmt *stmt;
    while ((stmt = sqlite3_next_stmt(db, NULL)) != NULL) {
        // Even if the preceding step failed, finalize destroys this statement.
        sqlite3_finalize(stmt);
    }
    return sqlite3_close(db);
}
