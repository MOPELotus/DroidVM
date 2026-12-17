// Execute transactions on the guest memory pager and the volatile guest mount.
// SQLite 3.44.3 sqlite3.h, sqlite3_vfs and sqlite3_os_init contracts.
#include <stddef.h>
#include "sqlite3.h"

#define PUBLIC __attribute__((visibility("default")))

PUBLIC sqlite3_int64 probe_sum;
PUBLIC sqlite3_int64 probe_time;
PUBLIC int probe_status;

int guest_register_android(sqlite3 *);
int guest_probe_phone(sqlite3 *);
int guest_probe_unicode(sqlite3 *);

static int query(sqlite3 *db) {
    int check = guest_register_android(db);
    if (check == SQLITE_OK) check = guest_probe_phone(db);
    if (check == SQLITE_OK) check = guest_probe_unicode(db);
    if (check != SQLITE_OK) return check;
    int rc = sqlite3_exec(db, "CREATE TABLE t(i INTEGER);"
                             "BEGIN; INSERT INTO t VALUES(12),(30); COMMIT;"
                             "BEGIN; DELETE FROM t; ROLLBACK;", NULL, NULL, NULL);
    if (rc != SQLITE_OK) return rc;
    sqlite3_stmt *stmt = NULL;
    rc = sqlite3_prepare_v2(db, "SELECT sum(i), unixepoch('now') FROM t",
                            -1, &stmt, NULL);
    if (rc != SQLITE_OK) return rc;
    rc = sqlite3_step(stmt);
    if (rc == SQLITE_ROW) {
        probe_sum = sqlite3_column_int64(stmt, 0);
        probe_time = sqlite3_column_int64(stmt, 1);
        rc = sqlite3_step(stmt);
    }
    int result = sqlite3_finalize(stmt);
    return rc == SQLITE_DONE ? result : rc;
}

PUBLIC sqlite3_int64 memory_sum;
PUBLIC sqlite3_int64 memory_time;
PUBLIC sqlite3_int64 reopened_sum;

static int reopen(const char *path) {
    sqlite3 *db = NULL;
    sqlite3_stmt *stmt = NULL;
    int rc = sqlite3_open_v2(path, &db, SQLITE_OPEN_READONLY, "guest");
    if (rc == SQLITE_OK) rc = sqlite3_prepare_v2(db, "SELECT sum(i) FROM t", -1, &stmt, NULL);
    if (rc == SQLITE_OK) rc = sqlite3_step(stmt);
    if (rc == SQLITE_ROW) {
        reopened_sum = sqlite3_column_int64(stmt, 0);
        rc = sqlite3_step(stmt);
    }
    int result = sqlite3_finalize(stmt);
    int closed = sqlite3_close(db);
    if (rc != SQLITE_DONE) return rc;
    return result == SQLITE_OK ? closed : result;
}

PUBLIC int JNI_OnLoad(void *vm, void *reserved) {
    sqlite3 *db = NULL;
    probe_status = sqlite3_open_v2(":memory:", &db,
                                   SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE, "guest");
    if (probe_status == SQLITE_OK) probe_status = query(db);
    int result = sqlite3_close(db);
    if (probe_status == SQLITE_OK) probe_status = result;
    memory_sum = probe_sum;
    memory_time = probe_time;
    const char *path = "/data/databases/probe.db";
    if (probe_status == SQLITE_OK) {
        db = NULL;
        probe_status = sqlite3_open_v2(path, &db,
                                       SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE, "guest");
        if (probe_status == SQLITE_OK) {
            probe_status = sqlite3_exec(db, "PRAGMA journal_mode=MEMORY;PRAGMA synchronous=OFF;",
                                        NULL, NULL, NULL);
        }
        if (probe_status == SQLITE_OK) probe_status = query(db);
        result = sqlite3_close(db);
        if (probe_status == SQLITE_OK) probe_status = result;
        if (probe_status == SQLITE_OK) probe_status = reopen(path);
    }
    return 0x00010006;
}
