#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Build the plugin against a GCC driver's plugin headers, compile a sample with
# and without it, and check that the plugin loads and the objects are identical.
#
# Usage: tests/smoke-plugin.sh [g++ driver]   (default: g++)

set -euo pipefail

cxx="${1:-g++}"
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

plugin_dir="$("$cxx" -print-file-name=plugin)"
[[ -f "$plugin_dir/include/gcc-plugin.h" ]] || { echo "no plugin headers for $cxx" >&2; exit 1; }

"$cxx" -shared -fPIC -fno-rtti -O2 -I"$plugin_dir/include" \
  "$here/../plugin/gnumonic-plugin.cc" -o "$work/gnumonic.so"

printf 'template <int N> int f() { return N + f<N - 1>(); }\ntemplate <> int f<0>() { return 0; }\nint main() { return f<50>(); }\n' > "$work/t.cc"
"$cxx" -O2 -fplugin="$work/gnumonic.so" -c "$work/t.cc" -o "$work/with.o"
"$cxx" -O2 -c "$work/t.cc" -o "$work/without.o"
cmp "$work/with.o" "$work/without.o"

echo "ok: $("$cxx" -dumpfullversion) plugin loads, objects identical"
