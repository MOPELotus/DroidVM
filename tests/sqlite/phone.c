// Android 16 external/sqlite/android/sqlite3_android.cpp:37,80-136,540-562,578-589.
// These SQL functions consume NUL-terminated UTF-8, with ASCII dialing syntax.
#include <stdbool.h>
#include <string.h>
#include "sqlite3.h"

typedef struct {
    const char *text;
    size_t left;
} Number;

static bool digit(char c) { return c >= '0' && c <= '9'; }

static bool dial(char c) {
    return digit(c) || c == '+' || c == '*' || c == '#';
}

static bool significant(char c, bool strict) {
    return dial(c) || (strict && ((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z')));
}

// OldPhoneNumberUtils.cpp:168-224, PhoneNumberUtils.cpp:343-365.
// Consume separators on both sides in the same step. A short local match
// cannot discard unvisited leading separators after one side runs out.
static size_t suffix(Number *a, Number *b, bool strict) {
    size_t count = 0;
    while (a->left && b->left) {
        char x = a->text[a->left - 1], y = b->text[b->left - 1];
        bool keep_x = significant(x, strict), keep_y = significant(y, strict);
        if (keep_x && keep_y) {
            if (x != y) break;
            count++;
            a->left--;
            b->left--;
        } else {
            a->left -= !keep_x;
            b->left -= !keep_y;
        }
    }
    return count;
}

// OldPhoneNumberUtils.cpp:50-155. The longest accepted prefix is 011
// followed by three digits. Classify the dialable subsequence only.
enum Prefix { OTHER, TRUNK, INTERNATIONAL, WITH_CODE };

static enum Prefix classify(Number number) {
    char token[6];
    size_t n = 0;
    for (size_t i = 0; i < number.left; i++) {
        if (!dial(number.text[i])) continue;
        if (n == sizeof(token)) return OTHER;
        token[n++] = number.text[i];
    }
    if (!n) return OTHER;
    if (n == 1 && token[0] == '0') return TRUNK;
    size_t pos;
    if (token[0] == '+') pos = 1;
    else if (n >= 2 && token[0] == '0' && token[1] == '0') pos = 2;
    else if (n >= 3 && token[0] == '0' && token[1] == '1' && token[2] == '1') pos = 3;
    else return OTHER;
    if (n == pos) return INTERNATIONAL;
    if (n - pos > 3) return OTHER;
    while (pos < n) if (!digit(token[pos++])) return OTHER;
    return WITH_CODE;
}

// OldPhoneNumberUtils.cpp:25,168-280. The final '+' exception uses the
// remaining byte counts, including punctuation, not the token counts.
static bool loose(Number a, Number b, size_t minimum) {
    if (!a.left || !b.left) return false;
    size_t count = suffix(&a, &b, false);
    if (count < minimum) return !a.left && !b.left;
    if (!a.left || !b.left) return true;
    enum Prefix x = classify(a), y = classify(b);
    if ((x == INTERNATIONAL && y == INTERNATIONAL) ||
        (x == WITH_CODE && y == TRUNK) || (x == TRUNK && y == WITH_CODE)) return true;
    if (a.left > 4 || b.left > 4 || (*a.text == '+') == (*b.text == '+')) return false;
    size_t greater = *a.text == '+' ? a.left : b.left;
    size_t lesser = *a.text == '+' ? b.left : a.left;
    return greater == lesser || greater == lesser + 1;
}

// PhoneNumberUtils.cpp:48-72. Match the platform's calling-code set,
// including historical entries. A third nonzero digit ends any longer code.
static bool complete(int code) {
    return code == 1 || code == 7 || code == 20 || code == 27 || code == 28 ||
           (code >= 30 && code <= 34) || code == 36 || code == 39 || code == 40 ||
           (code >= 43 && code <= 49) || (code >= 51 && code <= 58) ||
           (code >= 60 && code <= 66) || (code >= 81 && code <= 84) ||
           code == 86 || (code >= 89 && code <= 95) || code == 98 || code >= 100;
}

static char next_dial(const char **p) {
    while (**p && !dial(**p)) (*p)++;
    return **p ? *(*p)++ : 0;
}

// PhoneNumberUtils.cpp:140-230. Only commit the skipped prefix on success.
static int country(Number *n, bool thai) {
    const char *p = n->text;
    char lead = next_dial(&p);
    int code = 0;
    if (thai && lead == '1') {
        if (next_dial(&p) != '6' || *p != '6') return 0;
        p++;
        code = 66;
    } else {
        if (lead == '0') {
            char second = next_dial(&p);
            if (second != '0' && !(second == '1' && next_dial(&p) == '1')) return 0;
        } else if (lead != '+') return 0;
        do {
            char c = next_dial(&p);
            if (c < '1' || c > '9') return 0;
            code = code * 10 + (c - '0');
        } while (!complete(code));
    }
    n->left -= (size_t)(p - n->text);
    n->text = p;
    return code;
}

// PhoneNumberUtils.cpp:114-133,237-257,281-446.
static void skip_trunk(Number *n) {
    const char *p = n->text;
    if (digit(next_dial(&p))) {
        n->left -= (size_t)(p - n->text);
        n->text = p;
    }
}

// Return the only unmatched dial character, zero for none, or -1 for many.
static int residual(Number n) {
    int result = 0;
    for (size_t i = 0; i < n.left; i++) {
        if (!dial(n.text[i])) continue;
        if (result) return -1;
        result = n.text[i];
    }
    return result;
}

static bool strict(Number original_a, Number original_b) {
    for (int attempt = 0; attempt < 2; attempt++) {
        Number a = original_a, b = original_b;
        int x = country(&a, attempt == 0), y = country(&b, attempt == 0);
        if (x && y && x != y) return false;
        if (x && !y) skip_trunk(&b);
        if (y && !x) skip_trunk(&a);
        suffix(&a, &b, true);
        if (a.left && b.left) return false;
        if (x == y) {
            int remainder = residual(a.left ? a : b);
            return !remainder || (!x && remainder == '1');
        }
        Number domestic = x ? b : a;
        Number foreign = x ? a : b;
        int r = residual(foreign);
        if (domestic.left || (r && (r < '0' || r > '9'))) continue;
        // A single leading digit must agree with the original trunk.
        char first = *(x ? original_b.text : original_a.text);
        return !r || foreign.left != 1 || first == r;
    }
    return false;
}

static void equal_sql(sqlite3_context *ctx, int argc, sqlite3_value **argv) {
    const char *x = (const char *)sqlite3_value_text(argv[0]);
    const char *y = (const char *)sqlite3_value_text(argv[1]);
    if (!x || !y) {
        sqlite3_result_null(ctx);
        return;
    }
    Number a = {x, strlen(x)}, b = {y, strlen(y)};
    if (argc > 2 && sqlite3_value_int(argv[2])) {
        sqlite3_result_int(ctx, strict(a, b));
    } else {
        int minimum = argc == 4 ? sqlite3_value_int(argv[3]) : 0;
        sqlite3_result_int(ctx, loose(a, b, minimum > 0 ? (size_t)minimum : 7));
    }
}

// PhoneNumberUtils.cpp:453-482. A pause discards the suffix, but a plus
// already encountered there still suppresses earlier plus signs.
static void reversed_sql(sqlite3_context *ctx, int argc, sqlite3_value **argv) {
    (void)argc;
    const char *s = (const char *)sqlite3_value_text(argv[0]);
    if (!s) {
        sqlite3_result_null(ctx);
        return;
    }
    char result[40];
    int count = 0;
    bool plus = false;
    size_t i = strlen(s);
    while (i) {
        char c = s[--i];
        if (c == ',' || c == ';') count = 0;
        if (!dial(c) && c != 'N') continue;
        if (c == '+' && plus) continue;
        plus |= c == '+';
        if (count < 40) result[count++] = c;
    }
    sqlite3_result_text(ctx, result, count, SQLITE_TRANSIENT);
}

int guest_register_phone(sqlite3 *db) {
    for (int arity = 2; arity <= 4; arity++) {
        int rc = sqlite3_create_function(db, "PHONE_NUMBERS_EQUAL", arity, SQLITE_UTF8,
                                         NULL, equal_sql, NULL, NULL);
        if (rc != SQLITE_OK) return rc;
    }
    return SQLITE_OK;
}

int guest_register_reversed(sqlite3 *db) {
    return sqlite3_create_function(db, "_PHONE_NUMBER_STRIPPED_REVERSED", 1,
                                   SQLITE_UTF8, NULL, reversed_sql, NULL, NULL);
}
