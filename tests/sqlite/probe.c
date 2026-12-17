// Exercise SQLite inside the guest. Only the built-in memory pager is allowed.
// SQLite 3.44.3 sqlite3.h, sqlite3_vfs and sqlite3_os_init contracts.
#include <fcntl.h>
#include <time.h>
#include <unistd.h>
#include "sqlite3.h"

#define PUBLIC __attribute__((visibility("default")))

static int random_bytes(sqlite3_vfs *vfs, int n, char *out) {
    int fd = open("/dev/urandom", O_RDONLY);
    if (fd < 0) return 0;
    ssize_t count = read(fd, out, n);
    close(fd);
    return count < 0 ? 0 : (int)count;
}

static int current_time(sqlite3_vfs *vfs, sqlite3_int64 *millis) {
    struct timespec ts;
    if (clock_gettime(CLOCK_REALTIME, &ts)) return SQLITE_IOERR;
    // The SQLite VFS reports milliseconds since the Julian epoch.
    *millis = 210866760000000LL + 1000 * ts.tv_sec + ts.tv_nsec / 1000000;
    return SQLITE_OK;
}

int guest_file_size(void);
int guest_open(sqlite3_vfs *, const char *, sqlite3_file *, int, int *);
int guest_path(sqlite3_vfs *, const char *, int, char *);
int guest_access(sqlite3_vfs *, const char *, int, int *);
int guest_delete(sqlite3_vfs *, const char *, int);

static sqlite3_vfs memory = {
    .iVersion = 2, .szOsFile = sizeof(sqlite3_file), .mxPathname = 4096,
    .zName = "guest", .xOpen = guest_open, .xFullPathname = guest_path,
    .xAccess = guest_access, .xDelete = guest_delete, .xRandomness = random_bytes,
    .xCurrentTimeInt64 = current_time,
};

int sqlite3_os_init(void) {
    memory.szOsFile = guest_file_size();
    return sqlite3_vfs_register(&memory, 1);
}
int sqlite3_os_end(void) { return sqlite3_vfs_unregister(&memory); }

PUBLIC sqlite3_int64 probe_sum;
PUBLIC sqlite3_int64 probe_time;
PUBLIC int probe_status;

static int query(sqlite3 *db) {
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
