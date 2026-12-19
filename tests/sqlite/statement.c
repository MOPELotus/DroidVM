// Android 16 android_database_SQLiteConnection.cpp:396–458,495–508,543–556,576–666.
// The result occupies three little-endian words in the emulated address space.
#include <stdint.h>
#include <stddef.h>
#include <string.h>
#include <time.h>
#include "sqlite3.h"

enum Action { PREPARE, FINALIZE, RESET, EXECUTE, PRAGMA, LONG, STRING, BIND_FIRST_TEXT, COLUMN_NAME, CHANGES, COLUMN_COUNT, STEP, COLUMN, RESET_CURSOR, BIND_NULL, BIND_TEXT, BIND_LONG, BIND_DOUBLE, BIND_BLOB };

static int prepare(sqlite3 *db, const void *sql, int bytes, uint64_t *out) {
    sqlite3_stmt *statement = NULL;
    int rc = sqlite3_prepare16_v2(db, sql, bytes, &statement, NULL);
    if (rc != SQLITE_OK) return rc;
    if (!statement) return SQLITE_ERROR;
    out[0] = (uintptr_t)statement;
    out[1] = (uint32_t)sqlite3_bind_parameter_count(statement)
           | (uint64_t)sqlite3_stmt_readonly(statement) << 32;
    out[2] = sqlite3_column_count(statement);
    return SQLITE_OK;
}

// Android 16 android_database_SQLiteConnection.cpp:725–806. Read the
// native storage class before any conversion. TEXT uses the UTF-8 payload;
// the window supplies its trailing NUL separately. A zero-length BLOB may
// legitimately have a null address (sqlite3.h:5006–5021,5123–5152,5222–5256).
static int column(sqlite3 *db, sqlite3_stmt *stmt, int index, uint64_t *out) {
    if (index < 0 || index >= sqlite3_data_count(stmt)) return SQLITE_RANGE;
    out[0] = sqlite3_column_type(stmt, index);
    switch (out[0]) {
        case SQLITE_NULL:
            return SQLITE_OK;
        case SQLITE_INTEGER:
            out[1] = (uint64_t)sqlite3_column_int64(stmt, index);
            return SQLITE_OK;
        case SQLITE_FLOAT: {
            double number = sqlite3_column_double(stmt, index);
            memcpy(out + 1, &number, sizeof(number));
            return SQLITE_OK;
        }
        case SQLITE_TEXT:
            out[1] = (uintptr_t)sqlite3_column_text(stmt, index);
            if (!out[1]) return SQLITE_NOMEM;
            break;
        case SQLITE_BLOB:
            out[1] = (uintptr_t)sqlite3_column_blob(stmt, index);
            if (!out[1] && sqlite3_errcode(db) == SQLITE_NOMEM) return SQLITE_NOMEM;
            break;
        default:
            return SQLITE_MISMATCH;
    }
    out[2] = sqlite3_column_bytes(stmt, index);
    return SQLITE_OK;
}

static int run_statement(sqlite3 *db, int action, sqlite3_stmt *stmt,
                                uint64_t *out, const void *sql, int bytes, int index) {
    if (action == PREPARE) return prepare(db, sql, bytes, out);
    if (!stmt) return SQLITE_MISUSE;
    sqlite3_stmt *cursor = NULL;
    do {
        cursor = sqlite3_next_stmt(db, cursor);
        if (!cursor) return SQLITE_MISUSE;
    } while (cursor != stmt);

    if (action == COLUMN) return column(db, stmt, index, out);
    // Android 16 android_database_SQLiteConnection.cpp:848–906. Each
    // row has a new retry budget. bionic usleep.cpp:33–38 implements
    // usleep(1000) as this relative nanosleep on the guest scheduler.
    if (action == RESET_CURSOR) {
        (void)sqlite3_reset(stmt);
        return SQLITE_OK;
    }
    if (action == STEP) {
        int rc = sqlite3_step(stmt);
        for (int n = 0; n <= 50 && (rc == SQLITE_BUSY || rc == SQLITE_LOCKED); ++n) {
            const struct timespec delay = { .tv_nsec = 1000000 };
            (void)nanosleep(&delay, NULL);
            rc = sqlite3_step(stmt);
        }
        if (rc != SQLITE_ROW && rc != SQLITE_DONE) return rc;
        out[0] = rc;
        return SQLITE_OK;
    }
    // Android 16 android_database_SQLiteConnection.cpp:511–519,543–556.
    if (action == BIND_NULL) return sqlite3_bind_null(stmt, index);
    if (action == BIND_FIRST_TEXT || action == BIND_TEXT) {
        int slot = action == BIND_FIRST_TEXT ? 1 : index;
        return sqlite3_bind_text16(stmt, slot, sql, bytes, SQLITE_TRANSIENT);
    }
    // Android 16 android_database_SQLiteConnection.cpp:521–542,558–570.
    // The guest ABI carries scalars as eight little-endian bytes.
    if (action == BIND_LONG) {
        sqlite3_int64 value;
        if (bytes != sizeof(value)) return SQLITE_MISUSE;
        memcpy(&value, sql, sizeof(value));
        return sqlite3_bind_int64(stmt, index, value);
    }
    if (action == BIND_DOUBLE) {
        double value;
        if (bytes != sizeof(value)) return SQLITE_MISUSE;
        memcpy(&value, sql, sizeof(value));
        return sqlite3_bind_double(stmt, index, value);
    }
    if (action == BIND_BLOB) {
        return sqlite3_bind_blob(stmt, index, sql, bytes, SQLITE_TRANSIENT);
    }
    if (action == COLUMN_COUNT) {
        out[0] = sqlite3_column_count(stmt);
        return SQLITE_OK;
    }
    if (action == COLUMN_NAME) {
        if (index < 0 || index >= sqlite3_column_count(stmt)) return SQLITE_RANGE;
        const uint16_t *name = sqlite3_column_name16(stmt, index);
        if (!name) return SQLITE_NOMEM;
        size_t n = 0;
        while (name[n]) ++n;
        out[0] = (uintptr_t)name;
        out[1] = sizeof(*name) * n;
        return SQLITE_OK;
    }
    if (action == FINALIZE) {
        sqlite3_finalize(stmt);
        return SQLITE_OK;
    }
    if (action == RESET) {
        int rc = sqlite3_reset(stmt);
        return rc == SQLITE_OK ? sqlite3_clear_bindings(stmt) : rc;
    }
    if (action == EXECUTE || action == PRAGMA || action == CHANGES) {
        int rc;
        do { rc = sqlite3_step(stmt); } while (action == PRAGMA && rc == SQLITE_ROW);
        if (rc != SQLITE_DONE) return rc;
        if (action == CHANGES) out[0] = (uint32_t)sqlite3_changes(db);
        return SQLITE_OK;
    }
    if (action != LONG && action != STRING) return SQLITE_MISUSE;
    int rc = sqlite3_step(stmt);
    if (rc != SQLITE_ROW) return rc;
    if (action == LONG) {
        out[0] = sqlite3_column_int64(stmt, 0);
    } else {
        out[0] = (uintptr_t)sqlite3_column_text16(stmt, 0);
        if (!out[0] && sqlite3_errcode(db) == SQLITE_NOMEM) return SQLITE_NOMEM;
        out[1] = sqlite3_column_bytes16(stmt, 0);
    }
    return SQLITE_OK;
}

// Android 16 android_database_SQLiteCommon.cpp:136–147. Collect diagnostic
// text while the error is still current, before a reset or another step.
__attribute__((visibility("default")))
int droidvm_sqlite_statement_v1(sqlite3 *db, int action, sqlite3_stmt *stmt,
                                uint64_t *out, const void *sql, int bytes, int index) {
    int rc = run_statement(db, action, stmt, out, sql, bytes, index);
    if (rc != SQLITE_OK && rc != SQLITE_ROW) {
        int error = sqlite3_extended_errcode(db);
        if ((error & 255) == (rc & 255)) {
            const char *message = sqlite3_errmsg(db);
            out[0] = (uint32_t)error;
            out[1] = (uintptr_t)message;
            out[2] = message ? strlen(message) : 0;
        }
    }
    return rc;
}
