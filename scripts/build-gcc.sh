#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Build a GCC release from source into an isolated prefix, for developing and
# testing gnumonic against multiple GCC versions without touching the host.
#
# Usage: scripts/build-gcc.sh [--root DIR] [--jobs N] [--keep-build] <version>
#   e.g. scripts/build-gcc.sh 14.3.0
#
# Layout under the root directory (default: $GNUMONIC_TOOLCHAINS_DIR or ./toolchains):
#   downloads/gcc-<ver>.tar.xz   release tarball
#   src/gcc-<ver>/               extracted source (+ in-tree GMP/MPFR/MPC/ISL)
#   build/gcc-<ver>/             out-of-tree build directory
#   gcc-<ver>/                   install prefix (bin/gcc, bin/g++, plugin headers)
#
# src/ and build/ are removed after a successful install unless --keep-build is
# given; the tarball is kept so that rebuilding does not download again.
#
# Nothing is installed outside the root directory, and nothing is added to PATH.
# Remove the root directory to uninstall everything.

set -euo pipefail

root="${GNUMONIC_TOOLCHAINS_DIR:-$PWD/toolchains}"
jobs="$(nproc)"
keep_build=0
mirror="${GNUMONIC_GCC_MIRROR:-https://ftp.gnu.org/gnu/gcc}"

usage() {
  sed -n '7,8p' "$0" | sed 's/^# \{0,1\}//'
  exit "${1:-0}"
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --root) root="$2"; shift 2 ;;
    --jobs) jobs="$2"; shift 2 ;;
    --keep-build) keep_build=1; shift ;;
    -h|--help) usage 0 ;;
    -*) echo "unknown option: $1" >&2; usage 2 ;;
    *) break ;;
  esac
done
[[ $# -eq 1 ]] || usage 2
version="$1"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "invalid version: $version" >&2; exit 2; }

for tool in make m4 bzip2 tar xz curl g++; do
  command -v "$tool" >/dev/null || { echo "missing required tool: $tool" >&2; exit 1; }
done

mkdir -p "$root"
root="$(cd "$root" && pwd)"
name="gcc-$version"
tarball="$root/downloads/$name.tar.xz"
srcdir="$root/src/$name"
builddir="$root/build/$name"
prefix="$root/$name"

if [[ -x "$prefix/bin/gcc" ]]; then
  echo "already installed: $prefix"
  exit 0
fi

log() { printf '[build-gcc %s] %s\n' "$(date +%H:%M:%S)" "$*"; }

if [[ ! -f "$tarball" ]]; then
  log "downloading $name"
  mkdir -p "$root/downloads"
  curl -fL --retry 3 -o "$tarball.part" "$mirror/$name/$name.tar.xz"
  mv "$tarball.part" "$tarball"
fi

if [[ ! -f "$srcdir/.prerequisites-done" ]]; then
  log "extracting"
  rm -rf "$srcdir"
  mkdir -p "$root/src"
  tar -xJf "$tarball" -C "$root/src"
  log "fetching in-tree prerequisites (GMP/MPFR/MPC/ISL)"
  (cd "$srcdir" && ./contrib/download_prerequisites)
  touch "$srcdir/.prerequisites-done"
fi

log "configuring"
rm -rf "$builddir"
mkdir -p "$builddir"
cd "$builddir"
"$srcdir/configure" \
  --prefix="$prefix" \
  --enable-languages=c,c++ \
  --enable-plugin \
  --disable-bootstrap \
  --disable-multilib \
  --disable-nls

log "building with $jobs jobs"
make -j"$jobs"

log "installing"
make install-strip

plugin_dir="$("$prefix/bin/g++" -print-file-name=plugin)"
[[ -f "$plugin_dir/include/gcc-plugin.h" ]] || { echo "plugin headers not found in $plugin_dir" >&2; exit 1; }

if [[ $keep_build -eq 0 ]]; then
  log "removing source and build directories"
  cd "$root"
  rm -rf "$builddir" "$srcdir"
fi

log "done: $prefix ($("$prefix/bin/gcc" -dumpfullversion))"
