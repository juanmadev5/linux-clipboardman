#!/bin/bash
# Writes the notes of a release: the commits since the last one and how to install it.
# Usage: packaging/release-notes.sh VERSION
set -euo pipefail
cd "$(dirname "$0")/.."

readonly VERSION="$1"
readonly URL=https://github.com/juanmadev5/linux-clipboardman

previous=$(git describe --tags --abbrev=0 --match 'v*')

cat <<NOTES
## Changes

$(git log --no-merges --reverse --format='- %s' "$previous..HEAD")

## Install

| System | 64-bit PC (x86_64) | ARM (arm64) |
| --- | --- | --- |
| Debian, Ubuntu, Linux Mint | \`clipboardman_${VERSION}_amd64.deb\` | \`clipboardman_${VERSION}_arm64.deb\` |
| Fedora | \`clipboardman-$VERSION-1.x86_64.rpm\` | \`clipboardman-$VERSION-1.aarch64.rpm\` |
| Other distributions | \`clipboardman-$VERSION-linux-x86_64.tar.xz\` | \`clipboardman-$VERSION-linux-aarch64.tar.xz\` |

The [README]($URL#installation) explains how to install each one. They need glibc 2.34
and GTK 4.6, or newer.

**All the changes:** $URL/compare/$previous...v$VERSION
NOTES
