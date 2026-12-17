// Android 16 external/sqlite/android/sqlite3_android.cpp:55–76,509–539.
// The caller verifies the guest default locale is en or en-US. Only the
// UTF-8 storage path and printable ASCII have been checked against ICU 76.1.
#include <stdint.h>
#include <string.h>
#include <stddef.h>
#include "sqlite3.h"

__attribute__((visibility("default"), noreturn))
extern void droidvm_unsupported_unicode_collation(void);

// ICU4J 76.1 CollationElementIterator, U+0020 through U+007E in code order.
// Each character has exactly one element: primary (16), secondary (8),
// tertiary (8). verify-unicode.sh checks every entry and multi-unit order.
static const uint32_t elements[] = {
    0x04000505, 0x075a0505, 0x09740505, 0x0a920505, 0x0da60505, 0x0a940505, 0x0a8c0505, 0x096e0505,
    0x097a0505, 0x097c0505, 0x0a7c0505, 0x0c7a0505, 0x06000505, 0x050e0505, 0x08000505, 0x0a860505,
    0x12000505, 0x14000505, 0x16000505, 0x18000505, 0x1a000505, 0x1c000505, 0x1e000505, 0x20000505,
    0x22000505, 0x24000505, 0x07360505, 0x072a0505, 0x0c840505, 0x0c860505, 0x0c880505, 0x07640505,
    0x0a7a0505, 0x2b00059c, 0x2d00059c, 0x2f00059c, 0x3100059c, 0x3300059c, 0x3500059c, 0x3700059c,
    0x3900059c, 0x3b00059c, 0x3d00059c, 0x3f00059c, 0x4100059c, 0x4300059c, 0x4500059c, 0x4700059c,
    0x4900059c, 0x4b00059c, 0x4d00059c, 0x4f00059c, 0x5100059c, 0x5300059c, 0x5500059c, 0x570005a0,
    0x5900059c, 0x5b00059c, 0x5d00059c, 0x097e0505, 0x0a880505, 0x09800505, 0x0c0a0505, 0x050a0505,
    0x0c040505, 0x2b000505, 0x2d000505, 0x2f000505, 0x31000505, 0x33000505, 0x35000505, 0x37000505,
    0x39000505, 0x3b000505, 0x3d000505, 0x3f000505, 0x41000505, 0x43000505, 0x45000505, 0x47000505,
    0x49000505, 0x4b000505, 0x4d000505, 0x4f000505, 0x51000505, 0x53000505, 0x55000505, 0x57000505,
    0x59000505, 0x5b000505, 0x5d000505, 0x09820505, 0x0c8c0505, 0x09840505, 0x0c900505,
};

static void check_text(const unsigned char *s, int n) {
    for (int i = 0; i < n; ++i) {
        if (s[i] < 0x20 || s[i] > 0x7e)
            droidvm_unsupported_unicode_collation();
    }
}

static int compare_text(int primary_only, int n1, const void *v1, int n2, const void *v2) {
    const unsigned char *a = v1, *b = v2;
    // Validate both complete inputs even if an early difference decides order.
    check_text(a, n1);
    check_text(b, n2);

    // All primary weights are nonzero and all secondary weights are 5.
    // A prefix or ANY primary difference takes precedence over case.
    int tertiary = 0;
    for (int i = 0; i < n1 && i < n2; ++i) {
        uint32_t x = elements[a[i] - 0x20], y = elements[b[i] - 0x20];
        if ((x >> 16) != (y >> 16)) return (x >> 16) < (y >> 16) ? -1 : 1;
        if (!tertiary && x != y) tertiary = (x & 255) < (y & 255) ? -1 : 1;
    }
    if (n1 != n2) return n1 < n2 ? -1 : 1;
    return primary_only ? 0 : tertiary;
}

static int collate(void *context, int n1, const void *v1, int n2, const void *v2) {
    (void)context;
    return compare_text(0, n1, v1, n2, v2);
}

int guest_register_unicode(sqlite3 *db) {
    return sqlite3_create_collation_v2(db, "UNICODE", SQLITE_UTF8, NULL, collate, NULL);
}

// Android 16 android_database_SQLiteConnection.cpp:383–394 and
// sqlite3_android.cpp:431–507. Both named collations use UCOL_PRIMARY.
static int primary(void *context, int n1, const void *v1, int n2, const void *v2) {
    (void)context;
    return compare_text(1, n1, v1, n2, v2);
}

__attribute__((visibility("default")))
int droidvm_sqlite_register_localized_collators_v1(sqlite3 *db, const char *locale) {
    if (!locale || (strcmp(locale, "en_US") && strcmp(locale, "en-US")))
        droidvm_unsupported_unicode_collation();
    int rc = sqlite3_create_collation_v2(db, "LOCALIZED", SQLITE_UTF8, NULL, primary, NULL);
    if (rc != SQLITE_OK) return rc;
    return sqlite3_create_collation_v2(db, "PHONEBOOK", SQLITE_UTF8, NULL, primary, NULL);
}
