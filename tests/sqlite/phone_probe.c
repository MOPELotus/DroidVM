// Exercise the registered UTF-8 SQL functions through the SQLite 3.44.3 VM.
// Android 16 sqlite3_android.cpp:80-136; PhoneNumberUtils.cpp:281-482;
// OldPhoneNumberUtils.cpp:168-280.
#include <stddef.h>
#include "sqlite3.h"

int guest_probe_phone(sqlite3 *db) {
    static const char checks[] =
        "SELECT PHONE_NUMBERS_EQUAL(NULL,'1') IS NULL,"
        "PHONE_NUMBERS_EQUAL('12',NULL,0,2) IS NULL,"
        "PHONE_NUMBERS_EQUAL('','') IS 0,"
        "PHONE_NUMBERS_EQUAL('','',1) IS 1,"
        "PHONE_NUMBERS_EQUAL('5-062-781','6465062781') IS 1,"
        "PHONE_NUMBERS_EQUAL('5-062-781','6465062781',1) IS 0,"
        "PHONE_NUMBERS_EQUAL('5123',123,0,3) IS 1,"
        "PHONE_NUMBERS_EQUAL('5123',123,0,0) IS 0,"
        "PHONE_NUMBERS_EQUAL('5123',123,0,-1) IS 0,"
        "PHONE_NUMBERS_EQUAL('5123',123,-1,3) IS 0,"
        "PHONE_NUMBERS_EQUAL('012345678','+44 12345678') IS 1,"
        "PHONE_NUMBERS_EQUAL('+44 12345678','011 44 12345678',1) IS 1,"
        "PHONE_NUMBERS_EQUAL('+44 12345678','+33 12345678',1) IS 0,"
        "PHONE_NUMBERS_EQUAL('166234','+66234',1) IS 1,"
        "PHONE_NUMBERS_EQUAL('a123','b123',1) IS 0,"
        "PHONE_NUMBERS_EQUAL('a123','b123',0) IS 1,"
        "_PHONE_NUMBER_STRIPPED_REVERSED(NULL) IS NULL,"
        "_PHONE_NUMBER_STRIPPED_REVERSED('abc') IS '',"
        "_PHONE_NUMBER_STRIPPED_REVERSED(120) IS '021',"
        "_PHONE_NUMBER_STRIPPED_REVERSED('+(12)+3 #N*n') IS '*N#3+21',"
        "_PHONE_NUMBER_STRIPPED_REVERSED('+12,4+5;6') IS '21',"
        "_PHONE_NUMBER_STRIPPED_REVERSED('12'||char(0)||'34') IS '21',"
        "_PHONE_NUMBER_STRIPPED_REVERSED('90000100002000030000400005000060000700008')"
        " IS '8000070000600005000040000300002000010000'";
    sqlite3_stmt *stmt = NULL;
    int rc = sqlite3_prepare_v2(db, checks, -1, &stmt, NULL);
    if (rc != SQLITE_OK) return rc;
    rc = sqlite3_step(stmt);
    if (rc == SQLITE_ROW) {
        for (int i = 0; i < sqlite3_column_count(stmt); i++) {
            if (sqlite3_column_int(stmt, i) != 1) {
                sqlite3_finalize(stmt);
                return SQLITE_MISMATCH;
            }
        }
        rc = sqlite3_step(stmt);
    } else if (rc == SQLITE_DONE) {
        rc = SQLITE_ERROR;
    }
    int result = sqlite3_finalize(stmt);
    return rc == SQLITE_DONE ? result : rc;
}
