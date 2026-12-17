// Android 16 sqlite3_android.cpp:509–590, UTF16_STORAGE=0.
// The caller validates the guest locale for the UNICODE implementation.
#include "sqlite3.h"

int guest_register_unicode(sqlite3 *);
int guest_register_phone(sqlite3 *);
int guest_register_files(sqlite3 *);
int guest_register_reversed(sqlite3 *);

int guest_register_android(sqlite3 *db) {
    int rc = guest_register_unicode(db);
    if (rc == SQLITE_OK) rc = guest_register_phone(db);
    if (rc == SQLITE_OK) rc = guest_register_files(db);
    if (rc == SQLITE_OK) rc = guest_register_reversed(db);
    return rc;
}
