// Keep the pager in charge of the rollback journal. Scenario 1 interrupts
// a write after sqlite3_db_cacheflush (sqlite3.h:10299–10325), before COMMIT.
#include <errno.h>
#include <stddef.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
#include "sqlite3.h"
#define PUBLIC __attribute__((visibility("default")))
#define DATABASE "/data/db/main"
#define LOGFILE DATABASE "-journal"

PUBLIC int journal_scenario;
PUBLIC int journal_status;
PUBLIC int journal_value;
PUBLIC int journal_stage;

static int execute(sqlite3 *db, const char *sql) {
    return sqlite3_exec(db, sql, NULL, NULL, NULL);
}

static int value(sqlite3 *db) {
    sqlite3_stmt *stmt = NULL;
    int rc = sqlite3_prepare_v2(db, "SELECT v FROM t", -1, &stmt, NULL);
    if (rc != SQLITE_OK) return rc;
    rc = sqlite3_step(stmt);
    if (rc == SQLITE_ROW) {
        journal_value = sqlite3_column_int(stmt, 0);
        rc = sqlite3_step(stmt);
    }
    int end = sqlite3_finalize(stmt);
    return rc == SQLITE_DONE ? end : rc;
}

// Our xOpen leaves pMethods null on failure (sqlite3.h:742–747,1407–1411).
// Check an existing main file and its live rollback journal independently.
static int expect_rejected(const char *path, int kind, int expected) {
    sqlite3_vfs *vfs = sqlite3_vfs_find("guest");
    sqlite3_file *f = sqlite3_malloc(vfs->szOsFile);
    if (!f) return SQLITE_NOMEM;
    memset(f, 0xff, vfs->szOsFile);
    int rc = vfs->xOpen(vfs, path, f, kind | SQLITE_OPEN_READWRITE, NULL);
    int ok = rc == expected && f->pMethods == NULL;
    if (rc == SQLITE_OK) f->pMethods->xClose(f);
    sqlite3_free(f);
    return ok ? SQLITE_OK : SQLITE_MISMATCH;
}

// sqlite3.c:137438-137447,139778-139787. The autocheckpoint interval
// belongs to the connection and can be changed in DELETE journal mode.
static int pragma_value(sqlite3 *db, const char *sql, const char *expected) {
    sqlite3_stmt *stmt = NULL;
    int rc = sqlite3_prepare_v2(db, sql, -1, &stmt, NULL);
    if (rc != SQLITE_OK) return rc;
    rc = sqlite3_step(stmt);
    if (rc == SQLITE_ROW) {
        const char *value = (const char *)sqlite3_column_text(stmt, 0);
        rc = value && !strcmp(value, expected) ? sqlite3_step(stmt) : SQLITE_MISMATCH;
    } else if (rc == SQLITE_DONE) rc = SQLITE_MISMATCH;
    int end = sqlite3_finalize(stmt);
    return rc == SQLITE_DONE ? end : rc;
}

static int check_modes(sqlite3 *db) {
    int rc = pragma_value(db, "PRAGMA wal_autocheckpoint=37", "37");
    if (rc != SQLITE_OK) return rc;
    const char *bad[] = {
        "PRAGMA journal_mode=WAL", "PRAGMA journal_mode=PERSIST",
        "PRAGMA journal_mode=OFF",
        "PRAGMA synchronous=EXTRA", "PRAGMA synchronous=3",
        "PRAGMA locking_mode=EXCLUSIVE"
    };
    for (size_t i = 0; i < sizeof(bad) / sizeof(*bad); ++i) {
        if (execute(db, bad[i]) != SQLITE_ERROR ||
            strncmp(sqlite3_errmsg(db), "unsupported guest ", 18)) return SQLITE_MISMATCH;
    }
    if (expect_rejected(DATABASE, SQLITE_OPEN_MAIN_DB, SQLITE_BUSY) ||
        expect_rejected(DATABASE "-wal", SQLITE_OPEN_WAL, SQLITE_CANTOPEN) ||
        expect_rejected(DATABASE "-journal-other", SQLITE_OPEN_MAIN_JOURNAL, SQLITE_CANTOPEN) ||
        expect_rejected(LOGFILE, SQLITE_OPEN_TEMP_JOURNAL, SQLITE_CANTOPEN))
        return SQLITE_MISMATCH;
    sqlite3_file *file = NULL;
    rc = pragma_value(db, "PRAGMA wal_autocheckpoint", "37");
    if (rc != SQLITE_OK) return rc;
    rc = pragma_value(db, "PRAGMA journal_mode", "delete");
    if (rc != SQLITE_OK) return rc;
    rc = sqlite3_file_control(db, "main", SQLITE_FCNTL_FILE_POINTER, &file);
    if (rc != SQLITE_OK) return rc;
    if (file->pMethods->xSync(file, 0x80) != SQLITE_IOERR_FSYNC) return SQLITE_MISMATCH;
    sqlite3_vfs *vfs = sqlite3_vfs_find("guest");
    if (vfs->xDelete(vfs, DATABASE, 0) != SQLITE_IOERR_DELETE ||
        vfs->xDelete(vfs, LOGFILE, 1) != SQLITE_IOERR_DIR_FSYNC ||
        vfs->xDelete(vfs, LOGFILE, 0) != SQLITE_IOERR_DELETE_NOENT)
        return SQLITE_MISMATCH;
    return SQLITE_OK;
}

static int finalized(int truncated) {
    struct stat st;
    if (!truncated) return access(LOGFILE, F_OK) == -1 && errno == ENOENT;
    int exists = -1;
    sqlite3_vfs *vfs = sqlite3_vfs_find("guest");
    return !stat(LOGFILE, &st) && st.st_size == 0 &&
           vfs->xAccess(vfs, LOGFILE, SQLITE_ACCESS_EXISTS, &exists) == SQLITE_OK && !exists;
}

static int probe(sqlite3 *db) {
    journal_stage = 1;
    if (journal_scenario == 2) return value(db);
    int rc = check_modes(db);
    if (rc != SQLITE_OK) return rc;
    journal_stage = 2;
    rc = execute(db, journal_scenario == 3 ?
                 "PRAGMA synchronous=NORMAL" : "PRAGMA synchronous=FULL");
    if (rc != SQLITE_OK) return rc;
    int truncated = journal_scenario == 4 || journal_scenario == 5;
    rc = execute(db, truncated ? "PRAGMA journal_mode=TRUNCATE" : "PRAGMA journal_mode=DELETE");
    if (rc != SQLITE_OK) return rc;
    rc = execute(db, "CREATE TABLE t(v); BEGIN; INSERT INTO t VALUES(42); COMMIT;");
    if (rc != SQLITE_OK) return rc;
    if (!finalized(truncated)) return SQLITE_MISMATCH;
    journal_stage = 3;
    rc = execute(db, "BEGIN; UPDATE t SET v=99");
    if (rc != SQLITE_OK) return rc;
    rc = sqlite3_db_cacheflush(db);
    if (rc != SQLITE_OK) return rc;
    if (access(LOGFILE, F_OK)) return SQLITE_MISMATCH;
    journal_stage = 4;
    sqlite3_vfs *vfs = sqlite3_vfs_find("guest");
    if (expect_rejected(LOGFILE, SQLITE_OPEN_MAIN_JOURNAL, SQLITE_BUSY) ||
        vfs->xDelete(vfs, LOGFILE, 0) != SQLITE_IOERR_DELETE) return SQLITE_MISMATCH;
    if (journal_scenario == 1) return value(db);
    rc = execute(db, "ROLLBACK");
    if (rc != SQLITE_OK) return rc;
    if (!finalized(truncated)) return SQLITE_MISMATCH;
    if (journal_scenario == 5) {
        // sqlite3.c:63875–63919 deletes the old journal when leaving TRUNCATE.
        rc = execute(db, "PRAGMA journal_mode=DELETE");
        if (rc != SQLITE_OK) return rc;
        if (!finalized(0)) return SQLITE_MISMATCH;
    }
    return value(db);
}

PUBLIC int JNI_OnLoad(void *vm, void *reserved) {
    sqlite3 *db = NULL;
    int flags = SQLITE_OPEN_READWRITE | (journal_scenario == 2 ? 0 : SQLITE_OPEN_CREATE);
    journal_status = sqlite3_open_v2(DATABASE, &db, flags, "guest");
    if (journal_status == SQLITE_OK) journal_status = probe(db);
    if (journal_scenario != 1) {
        int end = sqlite3_close(db);
        if (journal_status == SQLITE_OK) journal_status = end;
    }
    return 0x00010006;
}
