#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (c) 2026 Ditka contributors
set -eu

zip="$1"
tag="$2"
output="$3"
archive="$("$(dirname "$0")/sparkle-archive.sh")"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
tar -xf "$archive" -C "$stage" bin/generate_appcast
mkdir "$stage/archives"
# Only the final, stapled archive belongs in the feed. In particular, the
# upload sent to Apple's notary service is a different ZIP.
cp "$zip" "$stage/archives/"
base_url=https://github.com/nsillik/ditka/releases
# Older clients cannot exclude other processes using the same bundle.
first_guarded_version=0.2.5
set -- --download-url-prefix "$base_url/download/$tag/" --link "$base_url/tag/$tag" \
    --maximum-deltas 0 --informational-update-versions "<$first_guarded_version" "$stage/archives"

if [ -n "${DITKA_SPARKLE_PRIVATE_KEY:-}" ]; then
    printf '%s\n' "$DITKA_SPARKLE_PRIVATE_KEY" |
        "$stage/bin/generate_appcast" --ed-key-file - "$@"
else
    "$stage/bin/generate_appcast" --account ditka "$@"
fi
feed="$stage/archives/appcast.xml"
xmllint --noout "$feed"
cutoff="$(xmllint --xpath 'string(//*[local-name()="informationalUpdate"]/*[local-name()="belowVersion"])' "$feed")"
if [ "$cutoff" != "$first_guarded_version" ]; then
    printf 'Unexpected Sparkle update cutoff: %s\n' "$cutoff" >&2
    exit 1
fi
# Sparkle emits a warning for a mismatched public key and can still write a
# feed without an enclosure signature. Reject that feed before publishing.
signature="$(xmllint --xpath 'string(//enclosure/@*[local-name()="edSignature"])' "$feed")"
if [ -z "$signature" ]; then
    printf 'Sparkle could not sign the release ZIP. Check that the signing keys match.\n' >&2
    exit 1
fi
mv -f "$feed" "$output"
