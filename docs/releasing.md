# Releasing Ditka

A push of an annotated `v<version>` tag starts the separate [Release macOS workflow](../.github/workflows/release.yml). The workflow checks that the tag matches `Cargo.toml` and points to a commit on `main`, runs tests, builds the app and Quick Look extension on an Apple Silicon runner, signs both with Developer ID, notarizes and staples the app, then creates a GitHub Release with a ZIP and SHA-256 checksum. CI on branches and pull requests never receives signing credentials.

The app has been validated on Apple Silicon. The current workflow publishes an `arm64` build. An Intel build needs its own validated runner and release asset.

## One-time setup

1. Get a **Developer ID Application** certificate from your [Apple Developer account](https://developer.apple.com/help/account/certificates/create-developer-id-certificates/), including its private key, and export it as a password-protected `.p12`. An Apple Development certificate cannot sign a public release. [Notarization requires Developer ID signing and the hardened runtime](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution).
2. Create a **team** App Store Connect API key for notarization. Record its key ID and issuer ID and download the `.p8` file. Apple says [individual API keys cannot use `notarytool`](https://developer.apple.com/documentation/appstoreconnectapi/creating-api-keys-for-app-store-connect-api).
3. Open [Settings → Environments → release](https://github.com/nsillik/ditka/settings/environments). This environment is already configured to accept only `v*` tags. Add the five environment secrets below. You can also require a reviewer there if desired.

| Secret | Value |
| --- | --- |
| `APPLE_DEVELOPER_ID_P12_BASE64` | Base64 of the exported `.p12` |
| `APPLE_DEVELOPER_ID_P12_PASSWORD` | Password used when exporting the `.p12` |
| `APPLE_NOTARY_KEY_BASE64` | Base64 of the team API key `.p8` |
| `APPLE_NOTARY_KEY_ID` | Team API key ID |
| `APPLE_NOTARY_ISSUER` | Team API issuer UUID |

You can paste the values in GitHub's secret fields or set the two file secrets directly from macOS without printing them:

```sh
base64 < certificate.p12 | tr -d '\n' | gh secret set APPLE_DEVELOPER_ID_P12_BASE64 --repo nsillik/ditka --env release
base64 < AuthKey_KEYID.p8 | tr -d '\n' | gh secret set APPLE_NOTARY_KEY_BASE64 --repo nsillik/ditka --env release
```

Set the password, key ID, and issuer ID through the GitHub secret fields or `gh secret set`'s interactive prompt. Keep the original files, password, and encoded values out of the repository. The workflow decodes them only into a temporary runner Keychain and files, then removes them after the run. [GitHub's signing guide](https://docs.github.com/en/actions/how-tos/deploy/deploy-to-third-party-platforms/sign-xcode-applications) documents this Keychain pattern.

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

Watch **Actions → Release macOS**. A successful run publishes `Ditka-v0.2.0-macos-arm64.zip` and `SHA256SUMS` on [GitHub Releases](https://github.com/nsillik/ditka/releases). No separate manual publishing step is needed. The workflow uses the repository's `GITHUB_TOKEN` to create the release; the Apple credentials stay in the `release` environment.

If a run fails before publication, fix the credentials or build and rerun the workflow for the same tag. Never move a published release tag. If GitHub created a draft during a partial asset upload, inspect or remove that draft before rerunning; the script refuses to overwrite an existing release.

For a local fallback, check out the version tag and run `./scripts/release-macos.sh` with `DITKA_SIGN_IDENTITY` set to a Developer ID Application identity and `DITKA_NOTARY_PROFILE` set to a locally stored `notarytool` Keychain profile. The script verifies that the tag is on `main` and already exists on GitHub; it does not create or move tags.

To install, unzip the archive, move `Ditka.app` into Applications, and open it once. The CLI is the executable inside the bundle; link it into your path if desired:

```sh
ln -s /Applications/Ditka.app/Contents/MacOS/ditka ~/.local/bin/ditka
```

Create `~/.local/bin` first if needed. The [guide](guide.md#finder-quick-look) covers enabling Quick Look. Verify the downloaded ZIP against `SHA256SUMS` with `shasum -a 256 -c SHA256SUMS` from the download directory.
