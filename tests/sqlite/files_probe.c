// Exercise actual SQL values and name resolution on the guest connection.
#include <stddef.h>
#include <string.h>
#include "sqlite3.h"
#define PUBLIC __attribute__((visibility("default")))
int guest_register_files(sqlite3 *db);
PUBLIC int files_status;
PUBLIC int files_result[10];

static int probe(sqlite3 *db) {
    sqlite3_stmt *stmt = NULL;
    int rc = sqlite3_prepare_v2(db,
        "SELECT _DELETE_FILE(NULL),"
        "_DELETE_FILE('/store/primary/../private/a'),"
        "_DELETE_FILE('/store/private/a'),"
        "_DELETE_FILE('/store/primary/a'),"
        "_DELETE_FILE('/store/primary/a'),"
        "_DELETE_FILE('/store/secondary/a'),"
        "_DELETE_FILE('/store/primary-extra/a'),"
        "_DELETE_FILE('/store/primary'),"
        "_DELETE_FILE('/store/primary/missing'),"
        "_DELETE_FILE('/store/primary/..')", -1, &stmt, NULL);
    if (rc != SQLITE_OK) return rc;
    rc = sqlite3_step(stmt);
    if (rc == SQLITE_ROW) {
        for (int i = 0; i < 10; ++i) {
            int type = sqlite3_column_type(stmt, i);
            files_result[i] = type == SQLITE_NULL ? -1 :
                              type == SQLITE_INTEGER ? sqlite3_column_int(stmt, i) : -2;
        }
        rc = sqlite3_step(stmt);
    }
    int end = sqlite3_finalize(stmt);
    if (rc != SQLITE_DONE) return rc;
    if (end != SQLITE_OK) return end;
    // _LOG is excluded by ENABLE_ANDROID_LOG. Arity is fixed at one.
    if (sqlite3_exec(db, "SELECT _LOG(1)", NULL, NULL, NULL) != SQLITE_ERROR ||
        strcmp(sqlite3_errmsg(db), "no such function: _LOG") != 0)
        return SQLITE_MISMATCH;
    if (sqlite3_exec(db, "SELECT _DELETE_FILE()", NULL, NULL, NULL) != SQLITE_ERROR)
        return SQLITE_MISMATCH;
    return SQLITE_OK;
}

PUBLIC int JNI_OnLoad(void *vm, void *reserved) {
    sqlite3 *db = NULL;
    files_status = sqlite3_open_v2(":memory:", &db,
                                   SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE, "guest");
    if (files_status == SQLITE_OK) files_status = guest_register_files(db);
    if (files_status == SQLITE_OK) files_status = probe(db);
    int end = sqlite3_close(db);
    if (files_status == SQLITE_OK) files_status = end;
    return 0x00010006;
}
