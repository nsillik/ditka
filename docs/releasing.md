# Releasing Ditka

A push of an annotated `v<version>` tag starts the separate [Release macOS workflow](../.github/workflows/release.yml). The workflow checks that the tag matches `Cargo.toml` and points to a commit on `main`, runs tests, builds the app and Quick Look extension on an Apple Silicon runner, signs both with Developer ID, notarizes and staples the app, then creates a GitHub Release with a ZIP, SHA-256 checksum, and signed Sparkle appcast. CI on branches and pull requests never receives signing credentials.

The app has been validated on Apple Silicon. The current workflow publishes an `arm64` build. An Intel build needs its own validated runner and release asset.

## One-time setup

1. Get a **Developer ID Application** certificate from your [Apple Developer account](https://developer.apple.com/help/account/certificates/create-developer-id-certificates/), including its private key, and export it as a password-protected `.p12`. An Apple Development certificate cannot sign a public release. [Notarization requires Developer ID signing and the hardened runtime](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution).
2. Create a **team** App Store Connect API key for notarization. Record its key ID and issuer ID and download the `.p8` file. Apple says [individual API keys cannot use `notarytool`](https://developer.apple.com/documentation/appstoreconnectapi/creating-api-keys-for-app-store-connect-api).
3. Open [Settings → Environments → release](https://github.com/nsillik/ditka/settings/environments). This environment is already configured to accept only `v*` tags. Add the environment secrets below. You can also require a reviewer there if desired.

| Secret | Value |
| --- | --- |
| `APPLE_DEVELOPER_ID_P12_BASE64` | Base64 of the exported `.p12` |
| `APPLE_DEVELOPER_ID_P12_PASSWORD` | Password used when exporting the `.p12` |
| `APPLE_NOTARY_KEY_BASE64` | Base64 of the team API key `.p8` |
| `APPLE_NOTARY_KEY_ID` | Team API key ID |
| `APPLE_NOTARY_ISSUER` | Team API issuer UUID |
| `DITKA_SPARKLE_PRIVATE_KEY` | Text from Sparkle's exported EdDSA private-key file |

Generate the Sparkle key from the pinned distribution's `bin/generate_keys --account ditka`. Save its printed public key as the release environment variable `DITKA_SPARKLE_PUBLIC_KEY` and export the matching private key with `bin/generate_keys --account ditka -x <private-key-file>`. Store an encrypted backup of the private key separately from the Developer ID credentials. Installations pin the public key from their bundle. Coordinate key rotation with [Sparkle's key-rotation procedure](https://sparkle-project.org/documentation/#rotating-signing-keys) before changing the environment variable. Recovery with a replacement key and pre-extraction verification requires a Developer ID-signed disk image. A manual download from GitHub remains available.

You can paste the values in GitHub's secret fields or set the file-based secrets directly from macOS without printing them:

```sh
base64 < certificate.p12 | tr -d '\n' | gh secret set APPLE_DEVELOPER_ID_P12_BASE64 --repo nsillik/ditka --env release
base64 < AuthKey_KEYID.p8 | tr -d '\n' | gh secret set APPLE_NOTARY_KEY_BASE64 --repo nsillik/ditka --env release
gh secret set DITKA_SPARKLE_PRIVATE_KEY --repo nsillik/ditka --env release < ditka-sparkle-private-key
```

Set the password, key ID, and issuer ID through the GitHub secret fields or `gh secret set`'s interactive prompt. Keep the original files, password, and encoded values out of the repository. The workflow imports Apple signing material into temporary files and a runner Keychain, then removes them after the run. Sparkle reads its release key from standard input. [GitHub's signing guide](https://docs.github.com/en/actions/how-tos/deploy/deploy-to-third-party-platforms/sign-xcode-applications) documents this Keychain pattern.

## Publish a version

1. Update the version in `Cargo.toml`, refresh `Cargo.lock`, commit, and push to `main`.
2. Wait for the **Check** workflow to pass for that commit. It runs the unsigned release build with `./scripts/release-macos.sh --check`.
3. Push an annotated tag for that exact commit. For version `0.2.0`:

```sh
git switch main
git pull --ff-only
git tag -a v0.2.0 -m 'Ditka v0.2.0'
git push origin v0.2.0
```

Watch **Actions → Release macOS**. A successful run publishes `Ditka-v0.2.0-macos-arm64.zip`, `SHA256SUMS`, and `appcast.xml` on [GitHub Releases](https://github.com/nsillik/ditka/releases). No separate manual publishing step is needed. The workflow uses the repository's `GITHUB_TOKEN` to create the release; the Apple credentials stay in the `release` environment.

After publication, verify that [the stable appcast](https://github.com/nsillik/ditka/releases/latest/download/appcast.xml) and its tag-specific enclosure are reachable without signing in. Every release marked **Latest** must carry its matching appcast. Keep the appcast’s `sparkle:belowVersion` cutoff at `0.2.5`. Earlier clients lack the bundle lock and must use the GitHub download. Starting with 0.2.5, Sparkle can install and relaunch when a single process is using the bundle. Finder and CLI launches share the same lock. Automatic checks remain separate from installation, which requires user confirmation.

If a run fails before publication, rerun it for the same tag after fixing the failure. GitHub creates a draft before uploading assets. The script refuses to overwrite an existing draft or published release. If a draft exists, publish it only after confirming all three assets match the same final build, including the enclosure length, signatures, and ZIP checksum. If any asset is missing and the original final build is unavailable, remove the unpublished draft and rerun the workflow. Never move a published release tag.

For a local fallback, check out the version tag and run `./scripts/release-macos.sh` with `DITKA_SIGN_IDENTITY` set to a Developer ID Application identity and `DITKA_NOTARY_PROFILE` set to a locally stored `notarytool` Keychain profile. Set `DITKA_SPARKLE_PUBLIC_KEY` and make the matching private key available in the local `ditka` Keychain account or the `DITKA_SPARKLE_PRIVATE_KEY` environment variable. The script verifies that the tag is on `main` and already exists on GitHub; it does not create or move tags.

To install, unzip the archive, move `Ditka.app` into Applications, and open it once. The CLI is the executable inside the bundle; link it into your path if desired:

```sh
ln -s /Applications/Ditka.app/Contents/MacOS/ditka ~/.local/bin/ditka
```

Create `~/.local/bin` first if needed. The [guide](guide.md#finder-quick-look) covers enabling Quick Look. Verify the downloaded ZIP against `SHA256SUMS` with `shasum -a 256 -c SHA256SUMS` from the download directory.
