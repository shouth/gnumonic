#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# The version of a pre-release of the commit checked out, from git alone:
# Cargo.toml's version (the release it leads to), the number of commits since
# the last release (a tag v<version> without a pre-release part), and the
# commit: 26.2.0-dev.12+4f0b1d0. Pre-releases are before their release and in
# the order of their commits, and nobody numbers them.
# Usage: GNUMONIC_VERSION=$(scripts/prerelease-version.sh) scripts/package.sh
set -eu
cd "$(dirname "$0")/.."

next=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)
if git rev-parse -q --verify "refs/tags/v$next" >/dev/null; then
  echo "v$next is released: raise the version in Cargo.toml first" >&2
  exit 1
fi
last=$(git describe --tags --abbrev=0 --match 'v[0-9]*' --exclude 'v*-*' 2>/dev/null || true)
if [ -n "$last" ]; then
  count=$(git rev-list --count "$last..HEAD")
else
  count=$(git rev-list --count HEAD)
fi
echo "$next-dev.$count+$(git rev-parse --short=7 HEAD)"
