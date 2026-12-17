// Build-time only. Capture the guest callback without linking a host SQLite.
#include <assert.h>
#include <setjmp.h>
#include <stdio.h>
#include <string.h>
#include "unicode.c"

static jmp_buf unsupported;
void droidvm_unsupported_unicode_collation(void) {
    longjmp(unsupported, 1);
}

static int (*compare)(void *, int, const void *, int, const void *);
static int registrations, fail_at;
static const char *names[] = {"UNICODE", "LOCALIZED", "PHONEBOOK"};

int sqlite3_create_collation_v2(sqlite3 *db, const char *name, int encoding, void *arg,
                               int (*fn)(void *, int, const void *, int, const void *),
                               void (*destroy)(void *)) {
    assert(!db && encoding == SQLITE_UTF8 && !arg && !destroy);
    assert(registrations < 3 && !strcmp(name, names[registrations]));
    if (registrations == 2) assert(compare == fn);
    compare = fn;
    return ++registrations == fail_at ? SQLITE_BUSY : SQLITE_OK;
}

static void reject(int byte, int right) {
    unsigned char text[] = {'a', (unsigned char)byte, 'b'};
    if (setjmp(unsupported) == 0) {
        if (right) compare(NULL, 1, "Z", 3, text);
        else compare(NULL, 3, text, 1, "Z");
        assert(0 && "out-of-domain byte accepted after a primary difference");
    }
}

// UnicodeOracle sends big-endian elements, length-prefixed ASCII words,
// then a row of sign + 1 for each left operand.
static unsigned get16(void) {
    int hi = getchar();
    int lo = getchar();
    assert(hi != EOF && lo != EOF);
    return (unsigned)hi * 256 + (unsigned)lo;
}

int main(int argc, char **argv) {
    assert(argc == 3);
    fail_at = 1;
    assert(guest_register_unicode(NULL) == SQLITE_BUSY && compare);
    if (!strcmp(argv[2], "primary")) {
        for (int stop = 2; stop <= 4; ++stop) {
            registrations = 1;
            fail_at = stop;
            int rc = droidvm_sqlite_register_localized_collators_v1(NULL, argv[1]);
            assert(rc == (stop == 4 ? SQLITE_OK : SQLITE_BUSY));
            assert(registrations == (stop == 2 ? 2 : 3));
        }
    } else {
        assert(!strcmp(argv[2], "tertiary"));
    }
    for (int i = 0; i < 256; ++i) {
        if (i >= 32 && i <= 126) continue;
        reject(i, 0);
        reject(i, 1);
    }
    _Static_assert(sizeof elements / sizeof *elements == 95, "printable ASCII");
    for (int i = 0; i < 95; ++i) {
        uint32_t hi = get16();
        assert(elements[i] == ((hi << 16) | get16()));
    }
    enum { count = 1 + 95 + 95 * 95 + 4 * 9 };
    static char words[count][128];
    int lengths[count];
    assert(get16() == count);
    for (int i = 0; i < count; ++i) {
        int n = lengths[i] = (int)get16();
        assert(n < (int)sizeof words[i]);
        assert(fread(words[i], 1, n, stdin) == (size_t)n);
    }
    for (int i = 0; i < count; ++i) {
        unsigned char row[count];
        assert(fread(row, 1, count, stdin) == count);
        for (int j = 0; j < count; ++j) {
            int actual = compare(NULL, lengths[i], words[i], lengths[j], words[j]);
            if (actual != row[j] - 1) {
                fprintf(stderr, "[%s] vs [%s] got %d expected %d\n",
                        words[i], words[j], actual, row[j] - 1);
                return 1;
            }
        }
    }
    assert(getchar() == EOF && !ferror(stdin));
    printf("%d ordered comparisons matched ICU 76.1\n", count * count);
}
