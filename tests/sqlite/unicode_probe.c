// Run on a UTF-8 connection after guest_register_unicode.
#include <stddef.h>
#include "sqlite3.h"

int guest_probe_unicode(sqlite3 *db) {
    static const char sql[] =
        "SELECT '' COLLATE UNICODE < ' '"
        " AND '_' COLLATE UNICODE < '-'"
        " AND '-' COLLATE UNICODE < '!'"
        " AND '10' COLLATE UNICODE < '2'"
        " AND 'w' COLLATE UNICODE < 'W'"
        " AND 'Aa' COLLATE UNICODE > 'aA'"
        " AND 'Az' COLLATE UNICODE > 'aA'"
        " AND 'aZ' COLLATE UNICODE > 'Ab'"
        " AND 'A' COLLATE UNICODE < 'aa'"
        " AND 'same' COLLATE UNICODE = 'same'";
    sqlite3_stmt *stmt = NULL;
    int rc = sqlite3_prepare_v2(db, sql, -1, &stmt, NULL);
    if (rc != SQLITE_OK) return rc;
    rc = sqlite3_step(stmt);
    if (rc == SQLITE_ROW) {
        rc = sqlite3_column_int(stmt, 0) == 1 ? sqlite3_step(stmt) : SQLITE_ERROR;
    } else if (rc == SQLITE_DONE) {
        rc = SQLITE_ERROR;
    }
    int result = sqlite3_finalize(stmt);
    return rc == SQLITE_DONE ? result : rc;
}
