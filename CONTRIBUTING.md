# Contributing

Ditka is deliberately small: a good reading experience, direct source editing, and comments you can hand back to an agent. Keep changes focused and preserve the keyboard workflow.

Start with an issue for a new feature. Bug reports are most useful with a small Markdown example, reproduction steps, and your macOS version. Remove private content before sharing documents or screenshots.

## Develop

Install Rust with rustup and Xcode Command Line Tools. `rust-toolchain.toml` selects the compiler; `Cargo.lock` pins dependencies.

```sh
cargo run -- docs/example.md
cargo fmt -p ditka -p ditka-quicklook-renderer --check
cargo test --locked --no-default-features --lib
cargo test --locked --features ui-tests
cargo test --locked -p ditka-quicklook-renderer
./scripts/package-macos.sh
./scripts/release-macos.sh --check
./scripts/test-quicklook.sh
```

For visual changes, check both themes and all three modes in the native app. Headless tests cover keyboard, layout, and document behavior; they do not replace a native check of rendering or IME input. Linux and Windows are not validated yet.

Quick Look uses a small Swift extension linked to the Rust renderer in `macos/quicklook`. The bridge test requires the release renderer built by the packaging script. Check previews in Finder with Space; `qlmanage -p` does not reliably exercise modern preview extensions.

The [guide](docs/guide.md) describes file handling and mode behavior. Third-party source and compatibility changes are documented in [vendor/README.md](vendor/README.md).

Maintainers: see [releasing](docs/releasing.md) for the signed and notarized GitHub release process.

## Screenshots

The README shows `docs/example.md` in the real app: light reader, dark source, and light comment mode, plus Finder's Quick Look preview in dark mode. Keep captures free of private documents and personal paths. Store window screenshots in `docs/screenshots` and check the README in Ditka as well as on GitHub.

Contributions to Ditka are licensed under GPL-3.0-or-later. Third-party components retain their original license terms.
