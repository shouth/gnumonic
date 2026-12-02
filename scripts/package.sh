#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# Builds a release: target/package/gnumonic-v<version>-<target>.tar.gz
# Usage: scripts/package.sh [TARGET]
# The version is Cargo.toml's, or a pre-release's in GNUMONIC_VERSION (see
# scripts/prerelease-version.sh); its build part (after "+") is not in the
# file's name.
set -eu
cd "$(dirname "$0")/.."

target=${1:-x86_64-unknown-linux-musl}
version=${GNUMONIC_VERSION:-$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)}
name=gnumonic-v${version%%+*}-$target
out=target/package

# C in the query engine (zstd) and the allocator: for musl, musl's compiler,
# or the system's without _FORTIFY_SOURCE, which needs glibc.
case $target in
*-musl)
  var=CC_$(echo "$target" | tr - _)
  if [ -z "$(printenv "$var")" ]; then
    if command -v musl-gcc >/dev/null; then
      export "$var=musl-gcc"
    else
      export "$var=gcc" "CFLAGS_$(echo "$target" | tr - _)=-U_FORTIFY_SOURCE -D_FORTIFY_SOURCE=0"
    fi
  fi
  # Not position-independent: no relocations to keep in the file.
  export RUSTFLAGS="${RUSTFLAGS:-} -C relocation-model=static"
  ;;
esac
cargo build --profile dist --locked --target "$target"
binary=target/$target/dist/gnumonic
if ! file "$binary" | grep -q 'static'; then
  echo "$binary is not statically linked" >&2
  exit 1
fi

rm -rf "${out:?}/$name"
mkdir -p "$out/$name"
cp "$binary" README.md LICENSE "$out/$name"
node scripts/licenses.mjs "$target" >"$out/$name/THIRD-PARTY-LICENSES.txt"
cp "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html" "$out/$name/RUST-STD-LICENSES.html"
tar -C "$out" --owner=0 --group=0 --numeric-owner -czf "$out/$name.tar.gz" "$name"
(cd "$out" && sha256sum "$name.tar.gz" >"$name.tar.gz.sha256")
echo "$out/$name.tar.gz"
