#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# Measures a small build with a gnumonic binary, as in the oldest systems that
# a release is for, where its tests cannot be built.
# Usage: scripts/smoke.sh GNUMONIC CXX
set -eu
gnumonic=$(realpath "$1")
cxx=$2
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
cd "$dir"

cat >a.cc <<'CXX'
#include <string>
#include <vector>
int main() { std::vector<std::string> v{"a"}; return static_cast<int>(v.size()) - 1; }
CXX

"$cxx" -O2 -c a.cc -o plain.o
"$gnumonic" --out session --compiler "$(command -v "$cxx")" sh -c "$cxx -O2 -c a.cc -o a.o" 2>&1 | tee log
# Not every system has cmp.
test "$(sha256sum <plain.o)" = "$(sha256sum <a.o)"
grep -q '1 compiler run recorded' log
if grep 'ld.so' log; then exit 1; fi
"$gnumonic" report --session session >report.txt
grep -q '  main ' report.txt
"$gnumonic" report --html --session session >/dev/null
test -s session/report.html
functions=$("$gnumonic" query --session session --format csv "select count(*) as n from function_cost" | tail -n 1)
test "$functions" -gt 0
echo "ok: $("$gnumonic" --version), $cxx $("$cxx" -dumpfullversion)"
