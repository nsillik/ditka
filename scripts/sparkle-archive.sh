#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (c) 2026 Ditka contributors
set -eu
cd "$(dirname "$0")/.."

version=2.10.1
sha256=1a856d2a9edb8e628de88121d7be04cf0e2167f8641650b78fca00b14244cf27
filename="Sparkle-$version.tar.xz"
archive="$PWD/target/$filename"
mkdir -p target
if ! printf '%s  %s\n' "$sha256" "$archive" | shasum -a 256 -c - >/dev/null 2>&1; then
    download="$(mktemp "$PWD/target/.sparkle.XXXXXXXX")"
    trap 'rm -f "$download"' EXIT
    curl --fail --silent --show-error --location --retry 2 \
        "https://github.com/sparkle-project/Sparkle/releases/download/$version/$filename" \
        -o "$download"
    printf '%s  %s\n' "$sha256" "$download" | shasum -a 256 -c - >&2
    mv -f "$download" "$archive"
fi
printf '%s\n' "$archive"
