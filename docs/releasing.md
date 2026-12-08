# Releasing Ditka

The release command builds the native macOS app and Quick Look extension, signs both with Developer ID, submits the app to Apple for notarization, staples the ticket, and publishes a ZIP plus SHA-256 checksum on [GitHub Releases](https://github.com/nsillik/ditka/releases). It runs on a Mac and produces an asset for that Mac's architecture (`arm64` or `x86_64`). The app has been validated on Apple Silicon; validate Intel separately before publishing an Intel asset.

The repository and CI contain no signing keys. CI runs `./scripts/release-macos.sh --check`, which builds and validates an ad-hoc signed bundle without contacting Apple or publishing a release.

## One-time setup

Get a **Developer ID Application** certificate from your [Apple Developer account](https://developer.apple.com/help/account/certificates/create-developer-id-certificates/) and install it with its private key in this Mac's Keychain. An **Apple Development** certificate cannot be used for public distribution. [Apple requires Developer ID signing and the hardened runtime for notarization](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution).

Store notarization credentials locally in the Keychain. For an Apple ID and app-specific password, `notarytool` prompts for the password:

```sh
xcrun notarytool store-credentials ditka-notary --apple-id YOUR_APPLE_ID --team-id YOUR_TEAM_ID
```

An App Store Connect API key also works; see `xcrun notarytool help store-credentials`. Do not commit the certificate, private key, password, or API key.

## Publish

1. Update the version in `Cargo.toml`, then refresh and commit `Cargo.lock` along with the intended changes. CI must pass on `main`.
2. On a clean, up-to-date `main`, run `./scripts/release-macos.sh --check` to exercise the bundle build and metadata checks.
3. Set the Developer ID identity and Keychain profile, then run the release command:

```sh
export DITKA_SIGN_IDENTITY='Developer ID Application: Your Name (TEAMID)'
export DITKA_NOTARY_PROFILE='ditka-notary'
./scripts/release-macos.sh
```

The script requires `gh` authentication with permission to publish releases to `nsillik/ditka`. It verifies the version and bundle IDs (`xyz.novelt.ditka` and `xyz.novelt.ditka.quicklook`), requires `main` to match `origin/main`, and refuses an existing release. It creates and pushes the annotated `v<version>` tag only after signing, notarization, stapling, and archive verification succeed. It then publishes `Ditka-v<version>-macos-<arch>.zip` and `SHA256SUMS` with generated release notes. Build and notarization output stays in ignored `target/release-assets/`.

If asset upload fails after the tag is pushed, inspect the release with `gh release view v<version>`. If GitHub created a draft, finish or delete it through `gh`. If no release exists, rerun the command from the same commit; the script accepts a tag already pointing to that commit. It will not overwrite a published release.

To install from the release, unzip the archive, drag `Ditka.app` into Applications, and open it once. The CLI is the executable inside the bundle; you can link it into your path:

```sh
ln -s /Applications/Ditka.app/Contents/MacOS/ditka ~/.local/bin/ditka
```

Create `~/.local/bin` first if needed. The [guide](guide.md#finder-quick-look) covers enabling the Quick Look extension. Verify the downloaded ZIP against `SHA256SUMS` using `shasum -a 256 -c SHA256SUMS` from the download directory.
