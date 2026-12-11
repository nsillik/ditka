#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (c) 2026 Ditka contributors
set -eu
cd "$(dirname "$0")/.."

mode="${1:-release}"
if [ "$mode" != release ] && [ "$mode" != --check ]; then
    printf 'Usage: %s [--check]\n' "$0" >&2
    exit 2
fi

version="$(cargo metadata --no-deps --locked --format-version 1 | jq -r '.packages[] | select(.name == "ditka") | .version')"
test -n "$version"
tag="v$version"
arch="$(uname -m)"
case "$arch" in arm64|x86_64) ;; *) printf 'Unsupported macOS architecture: %s\n' "$arch" >&2; exit 1 ;; esac

if [ "$mode" = release ]; then
    if [ -n "$(git status --porcelain)" ]; then
        printf 'Release requires a clean working tree.\n' >&2
        exit 1
    fi
    : "${DITKA_SIGN_IDENTITY:?Set DITKA_SIGN_IDENTITY to a Developer ID Application identity}"
    : "${DITKA_SPARKLE_PUBLIC_KEY:?Set DITKA_SPARKLE_PUBLIC_KEY to the Sparkle public key}"
    if ! printf '%s\n' "$version" | LC_ALL=C grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$'; then
        printf 'The macOS release workflow publishes stable versions only.\n' >&2
        exit 1
    fi
    export DITKA_SPARKLE_FEED_URL=https://github.com/nsillik/ditka/releases/latest/download/appcast.xml
    if [ -n "${DITKA_NOTARY_PROFILE:-}" ]; then
        set -- --keychain-profile "$DITKA_NOTARY_PROFILE"
    else
        : "${DITKA_NOTARY_KEY_FILE:?Set DITKA_NOTARY_PROFILE or DITKA_NOTARY_KEY_FILE}"
        : "${DITKA_NOTARY_KEY_ID:?Set DITKA_NOTARY_KEY_ID for App Store Connect notarization}"
        : "${DITKA_NOTARY_ISSUER:?Set DITKA_NOTARY_ISSUER for a team API key}"
        set -- --key "$DITKA_NOTARY_KEY_FILE" --key-id "$DITKA_NOTARY_KEY_ID" --issuer "$DITKA_NOTARY_ISSUER"
    fi
    case "$DITKA_SIGN_IDENTITY" in
        'Developer ID Application:'*) ;;
        *) printf 'A Developer ID Application identity is required for public releases.\n' >&2; exit 1 ;;
    esac
    security find-identity -v -p codesigning | grep -F "\"$DITKA_SIGN_IDENTITY\"" >/dev/null || {
        printf 'Developer ID Application identity not found in the Keychain.\n' >&2
        exit 1
    }
    if [ "$(gh repo view --json nameWithOwner --jq '.nameWithOwner')" != nsillik/ditka ]; then
        printf 'Release this project from the nsillik/ditka GitHub repository.\n' >&2
        exit 1
    fi
    git fetch --tags origin main
    if ! git merge-base --is-ancestor HEAD origin/main; then
        printf 'Release tag must point to a commit on main.\n' >&2
        exit 1
    fi
    if ! git rev-parse -q --verify "refs/tags/$tag" >/dev/null ||
        [ "$(git rev-list -n 1 "$tag")" != "$(git rev-parse HEAD)" ]; then
        printf 'Check out %s at its tagged commit.\n' "$tag" >&2
        exit 1
    fi
    if [ -z "$(git ls-remote --tags origin "refs/tags/$tag")" ]; then
        printf 'Push %s to origin before releasing.\n' "$tag" >&2
        exit 1
    fi
    if gh release view "$tag" --json url >/dev/null 2>&1; then
        printf '%s already has a GitHub release or draft.\n' "$tag" >&2
        exit 1
    fi
fi

if [ "$mode" = --check ]; then
    DITKA_SIGN_IDENTITY=- ./scripts/package-macos.sh
else
    ./scripts/package-macos.sh
fi
bundle="target/Ditka.app"
extension="$bundle/Contents/PlugIns/DitkaQuickLook.appex"
for item in "$bundle" "$extension"; do
    plist="$item/Contents/Info.plist"
    test "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$plist")" = "$version"
    test "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$plist")" = "$version"
done
test "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$bundle/Contents/Info.plist")" = xyz.novelt.ditka
test "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$extension/Contents/Info.plist")" = xyz.novelt.ditka.quicklook
codesign --verify --deep --strict "$bundle"
test -L "$bundle/Contents/Frameworks/Sparkle.framework/Sparkle"
test -x "$bundle/Contents/Frameworks/Sparkle.framework/Sparkle"
test -s "$bundle/Contents/Resources/Sparkle-LICENSE.txt"

if [ "$mode" = --check ]; then
    printf 'Release build check passed for %s (%s). No release was published.\n' "$tag" "$arch"
    exit 0
fi

assets="target/release-assets/$tag"
mkdir -p "$assets"
upload="$assets/notary-upload.zip"
ditto -c -k --keepParent --sequesterRsrc "$bundle" "$upload"
result="$assets/notary-result.json"
if ! xcrun notarytool submit "$upload" "$@" --wait --output-format json > "$result"; then
    cat "$result" >&2
    exit 1
fi
if [ "$(jq -r '.status' "$result")" != Accepted ]; then
    jq -r '.message // .status // "Notarization failed"' "$result" >&2
    id="$(jq -r '.id // empty' "$result")"
    if [ -n "$id" ]; then
        xcrun notarytool log "$id" "$@" >&2 || true
    fi
    exit 1
fi
xcrun stapler staple "$bundle"
xcrun stapler validate "$bundle"
codesign --verify --deep --strict "$bundle"
spctl --assess --type exec --verbose "$bundle"

filename="Ditka-$tag-macos-$arch.zip"
ditto -c -k --keepParent --sequesterRsrc "$bundle" "$assets/$filename"
(cd "$assets" && shasum -a 256 "$filename" > SHA256SUMS)
./scripts/make-appcast.sh "$assets/$filename" "$tag" "$assets/appcast.xml"

cat > "$assets/install.md" <<'EOF'
### Install on macOS

Unzip the download, move `Ditka.app` to `/Applications`, and open it.

For Terminal use, choose **Ditka → Install Command-Line Tool…**, or run:

```sh
sudo mkdir -p /usr/local/bin
sudo ln -s /Applications/Ditka.app/Contents/MacOS/ditka /usr/local/bin/
```

Run `ditka --help` to verify the install. If your shell can't find it, add `/usr/local/bin` to your `PATH`.
EOF

gh release create "$tag" "$assets/$filename" "$assets/SHA256SUMS" "$assets/appcast.xml" \
    --repo nsillik/ditka --verify-tag --latest --title "Ditka $tag" --notes-file "$assets/install.md" --generate-notes
