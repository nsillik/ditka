# Ditka

**Read what your agents write. Make it yours.**

A tiny, native Markdown reader, editor, and commenting app. Beautiful type, almost no chrome, and your hands on the keyboard. Written in Rust and GPUI.

![Ditka’s quiet reading view in light mode](docs/screenshots/read.png)

## Three modes. One document.

- **Read.** Just the page. Move with `j` / `k`, find with `/`, jump with `gg` / `G`.
- **Edit.** Press `i`. Raw Markdown, styled headings, and syntax-colored code. `Esc` brings you back, right where you were.
- **Comment.** Press `m`. Highlight a passage, leave a note, then copy all your comments back to your agent.

![Styled Markdown source in dark mode](docs/screenshots/source.png)

![Comments alongside the document](docs/screenshots/comments.png)

Light and dark themes. Local images. Mermaid diagrams. One window per document. Files reload when your agents update them; unsaved work stays protected. No Electron, browser, or background service.

## A little Space to read.

Select a Markdown file in Finder and press **Space**. Quick Look brings Ditka’s typography, syntax colors, and light/dark styling to a preview—without launching the app.

![Ditka’s Quick Look preview in Finder, with styled headings and syntax-highlighted Rust](docs/screenshots/quicklook.png)

Included in the macOS app bundle. [Setup and preview limits](docs/guide.md#finder-quick-look).

## Try it

**macOS first.** Signed and notarized downloads will appear on [GitHub Releases](https://github.com/nsillik/ditka/releases). Unzip the archive, move `Ditka.app` to Applications, and open it once. Then select a Markdown file in Finder and press **Space** for Quick Look.

To use `ditka` in Terminal, choose **Ditka → Install Command-Line Tool…** after opening the app from Applications, or run:

```sh
sudo mkdir -p /usr/local/bin
sudo ln -s /Applications/Ditka.app/Contents/MacOS/ditka /usr/local/bin/
```

Run `ditka --help` to verify the install. If your shell can't find it, add `/usr/local/bin` to your `PATH`.

To build from source, install Rust through rustup and Xcode Command Line Tools:

```sh
cargo run --release -- README.md
cargo install --path . --locked
```

```sh
ditka notes.md
ditka --edit draft.md
cat report.md | ditka - --title "Agent report"
```

For a macOS app bundle: `./scripts/package-macos.sh`, then `open target/Ditka.app`.

Press `?` for keys. Save with `⌘S`. Comments live separately from your Markdown and are copied—not sent—when you ask.

[Full guide](docs/guide.md) · [Contributing](CONTRIBUTING.md) · [GPL v3 or later](LICENSE)

## License

Copyright (c) 2026 Ditka contributors. Ditka is free software under the [GNU General Public License, version 3 or later](LICENSE). Third-party components retain their own licenses.
