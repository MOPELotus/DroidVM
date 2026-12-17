#!/usr/bin/env bash
# Optional differential check. Requires JDK 11+, a C compiler, and the
# sqlite3.h downloaded by build.sh. No host SQLite library is used.
set -euo pipefail
cd "$(dirname "$0")/../.."
out=target/sqlite
work=$(mktemp -d "$out/verify.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
jar=${DROIDVM_ICU4J:-"$work/icu4j.jar"}
if [[ -z "${DROIDVM_ICU4J:-}" ]]; then
    curl -fsSL --retry 3 --max-time 120 -o "$jar" \
        https://repo.maven.apache.org/maven2/com/ibm/icu/icu4j/76.1/icu4j-76.1.jar
fi
echo "732cdf18121b1642899da1f5e37e52cc7f48e3ec07fa737105d4603976781b33  $jar" | sha256sum --check
cc -std=c11 -O2 -Wall -Wextra -Werror -I"$out" tests/sqlite/unicode_check.c -o "$work/check"
javac -cp "$jar" -d "$work" tests/sqlite/UnicodeOracle.java
verify() {
    echo "Checking $1 $2"
    java -Duser.language=en -Duser.country=US -cp "$jar:$work" UnicodeOracle "$1" "$2" |
        "$work/check" "$1" "$2"
}
verify en tertiary
verify en-US tertiary
verify en_US primary
verify en-US primary
