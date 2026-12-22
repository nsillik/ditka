# Ditka guide

[Back to the overview](../README.md).

A quiet, native Markdown reader and modal source editor, written in Rust and GPUI. One document per window. Warm paper, Charter body text, a narrow reading measure, and almost no chrome. Scrollbars are hidden in every mode; trackpad, wheel, and keyboard scrolling remain available.

Press **i** to edit the raw Markdown, **m** to comment, and **Esc** to read again. Save Markdown explicitly; changing modes never writes it to disk. Comments save separately.

## Run

The initial target is **macOS**. The toolchain is pinned to Rust 1.100.1 because the pinned GPUI release uses APIs unavailable on older stable compilers. Install Xcode Command Line Tools and Rust through rustup, then:

```sh
cargo run --release -- report.md
cargo run --release -- --edit notes.md
cargo install --path . --locked
```

```sh
ditka report.md                       # read an existing file
ditka report.md notes.md              # one window per document
ditka --edit notes.md                 # edit; missing files start empty
ditka --line 42 notes.md              # edit at a 1-based source line
ditka report.md --readonly            # prevent edits and saves
ditka report.md --theme dark          # override saved appearance for this launch
agent | ditka - --title 'Agent report' # stdin is read through EOF
```

No arguments opens a small welcome document. Piped input is also detected without `-`; an empty implicit stdin opens the welcome document. Use `-` explicitly to view an empty pipe as an empty document. Stdin documents can be saved with Save As.

Each invocation runs in the foreground until all of its windows close: a harness can wait for the process without a separate `--wait` flag. Use `ditka report.md &` to return immediately. There is no server, hidden daemon, webview, or single-instance forwarding. Startup/read errors exit nonzero and go to stderr. The app does not print edited content to stdout.

For a local app bundle:

```sh
./scripts/package-macos.sh
open target/Ditka.app
```

Open more documents with **⌘O** (multiple selection supported), **File → Open**, or `:open /path/to/file.md`. Each document gets its own window and retains its editing mode, scroll position, undo history, comments, and unsaved changes. Opening the same canonical file again within that process brings its existing window forward. **⌘N** opens an empty source document; **⌘`** or **C-x o** moves to the next document window.

**⌘W**, `q`, and the close button close only the current window. **⌘Q** checks each window before quitting; Cancel or an unfinished comment draft stops the quit. The process exits when its last window closes, preserving the foreground CLI/harness contract. Appearance is shared across windows in the same process.

`:e /path/to/file.md` requires saving changes first. If the file is open in another window, Ditka switches to that window. Otherwise, it replaces the current document. `:new` opens an empty window, and `:new <path>` is an alias for `:open <path>`. Relative paths resolve beside the current document; spaces in paths are supported. The macOS bundle accepts Markdown files through Finder's **Open With** and file-open events; it does not change your default Markdown application. Opening the bundle by itself shows the welcome page. Linux and Windows have not been validated.

## Check for updates on macOS

Choose **Ditka → Check for Updates…**. When a new version is available, choose **Install Update**, then **Install and Relaunch**. Save any changes when Ditka asks before quitting.

Quit other copies of Ditka first, including any opened from Terminal. You can keep multiple documents open in one copy. While an update check or installation is active, finish or dismiss it before launching another copy from Terminal.

If you’re running **0.2.4 or earlier**, choose **Learn More…** to download the release from GitHub. Quit all copies of Ditka and replace the app in Applications. The command-line symlink keeps working if the location stays the same. Starting with 0.2.5, subsequent updates can be installed in the app.

Ditka checks about once a day while it runs. To turn this off, deselect **Ditka → Automatically Check for Updates**. Manual checks are still available.

## Finder Quick Look

The macOS app bundle includes a Quick Look extension. Build it with `./scripts/package-macos.sh`, copy `target/Ditka.app` to your Applications folder, and open it once. In Finder, select an `.md`, `.markdown`, or `.mdown` file and press **Space**. If macOS has not enabled it automatically, enable **Ditka Quick Look** in **System Settings → General → Login Items & Extensions → Quick Look**. Installing only the CLI with `cargo install` does not install the extension.

Previews use Ditka's typography, syntax colors, and the system's light/dark appearance. They are read-only and do not launch Ditka. The renderer runs locally in Rust; macOS displays the generated HTML, with no scripts or network access. Preview input is limited to 2 MiB of UTF-8 Markdown. Larger documents can still be opened in Ditka.

Quick Look's sandbox grants access to the selected document, not its neighboring images. Embedded image data URLs render; other images show their alt text and an **Open in Ditka** hint. Mermaid blocks appear as source. For diagrams, local images, editing, and comments, open the document in Ditka.

The packaging script signs the app and extension ad hoc for local use. [GitHub release builds](releasing.md) use a Developer ID signature and Apple notarization.

## Keys

`C-` means Control, `M-` means Option/Alt, and `⌘` means Command. These are reader bindings; ordinary typing works in source mode.

| Action | Keys |
| --- | --- |
| Open documents / new document | `⌘O` / `⌘N` |
| Next document window | `⌘``, `C-x o` |
| Enter source | `i`, `e`, `⌘E` |
| Enter / leave comment mode | `m` / `Esc` |
| Comment on highlighted text | `c`, Enter (in comment mode) |
| Save comment | `⌘Enter`, `C-Enter` |
| Copy all comments for an agent | `⌘⇧C` (in comment mode) |
| Return to reader / dismiss prompt | `Esc`, `C-[`, `C-g` |
| Scroll | `j` / `k`, arrows, `C-n` / `C-p` |
| Page down / up | `Space` / `b`, `C-f` / `C-b`, `C-v` / `M-v`, Page Down / Up |
| Half page down / up | `C-d` / `C-u` |
| Beginning / end | `gg` / `G`, Home / End, `M-<` / `M->` |
| Find literal text, case-insensitive | `/`, `C-s`, `⌘F` |
| Next / previous match | `n` / `N`; Enter / Shift-Enter in search |
| Save | `⌘S`, `C-x C-s` |
| Save As | `⌘⇧S` |
| Reload | `⌘R` |
| Close window | `q`, `⌘W` |
| Quit all windows | `⌘Q`, `C-x C-c` |
| Larger / smaller / reset text | `⌘+`, `⌘−`, `⌘0` |
| Toggle light / dark | `⌘⇧T` |
| Keyboard help | `?` |
| Command prompt | `:` |

The command prompt accepts `w`, `q`, `wq`, `x`, `q!`, `e`, `e!`, `help`, `theme`, `e <path>`, `open <path>`, and `new [path]`. `q!` discards unsaved edits; `e!` replaces the buffer from disk. Ordinary close and reload ask before discarding edits.

Source mode has native selection, clipboard, undo/redo, soft wrapping, and Emacs-style movement: `C-f/b/n/p`, `C-a/e`, `M-f/b`, `C-d/h`, and `C-k` (delete to end of line). These are familiar shortcuts, not a full Vim or Emacs implementation: there is no Vim operator grammar, visual mode, kill ring, or general Ex parser. Undo history persists when switching between reading and editing. The two modes share a document location: entering source places the caret near the top visible reading line, and returning to the reader follows the source viewport. Source keeps every Markdown marker visible in a monospaced font, with the reader’s heading sizes and weights, bold/italic/strikethrough text, link colors, and inline-code styling. Fenced code stays syntax highlighted in both modes; unknown languages use plain code text. Formatting updates as you type, and changing appearance or text size preserves selection and undo history. Both modes share the same column width and body line spacing. Position matching within wrapped paragraphs and complex blocks is approximate.

## Appearance

Click the small **Light / Dark / System** control at the bottom left to cycle appearances, or press **⌘⇧T** to switch directly between light and dark. All three document modes use the same palette. **System** follows operating-system appearance changes live and is the default until you choose a preference.

The command prompt also accepts `:theme light`, `:theme dark`, and `:theme system`. Your choice is remembered in Ditka's application data directory (`~/Library/Application Support/Ditka/settings.json` on macOS). `--theme light|dark|system` overrides the saved choice for that launch.

## Comments for your agent

Press **m**, highlight any passage in the reader, then press **c** or click **Comment on highlight**. Write your note and press **⌘Enter** to save it. The right-hand list shows the quoted passage and comment; click a quote to return to that passage. Comments can be edited or deleted. **Esc** hides the entire panel and all comment highlights. Unfinished drafts survive mode changes; post or discard them before closing or opening another document.

**Copy all** (or **⌘⇧C**) copies one Markdown block containing the document path, each highlighted passage, its current source line range, and your comment—ready to paste into an agent. It includes saved comments, not an unfinished draft. **Clear all** removes saved comments; **Copy & clear** copies the same complete bundle before clearing them. Both offer **Undo**, available until the next comment change or until you close/open a document. If saving the cleared state fails, comments stay intact. Nothing is sent automatically.

Comments are stored separately in the application's data directory, keyed by the document's canonical full path: `~/Library/Application Support/Ditka/comments` on macOS, `$XDG_DATA_HOME/ditka/comments` (default `~/.local/share/ditka/comments`) on Linux, and `%APPDATA%/Ditka/comments` on Windows. No files are added beside the Markdown. Comments on stdin or other untitled documents stay in memory until you save the document with Save As. Save As copies comments to the new document's identity; moving or renaming a file outside Ditka does not migrate its comments.

Passage anchors use source text and surrounding context, so they follow insertions elsewhere in the document. Changed, removed, or ambiguous passages remain in the list and export as **Passage changed or removed**. Two windows cannot silently overwrite each other's comment changes: reopen the document to load the latest saved comments. `--readonly` allows viewing and copying existing comments but prevents adding, editing, or deleting them.

## Working alongside agents

Files are watched by default, including atomic replacements. Changes are coalesced for 180 ms; no polling timer runs while idle. A clean reader reloads automatically. If you're editing or have unsaved changes, the buffer stays intact and a notice appears. `--no-watch` disables this.

Before saving, Ditka compares the current disk contents with its last accepted snapshot. A conflict refuses the save. Use Save As to retain both versions, or reload to accept the external version. Saves that write use a temporary file in the same directory and an atomic rename. Existing permissions, symlinks, and UTF-8 BOMs are preserved. An unchanged document keeps its original bytes, including on Save As. When an edited file has mixed line endings, Ditka keeps the terminators of lines it can align with the saved version. Unmatched lines use CRLF if the file opened with any CRLF terminators, and LF otherwise. Save As requires a new filename and never replaces an existing file. Like most editors without a cooperating lock protocol, the check and rename are separate filesystem operations; concurrent writers should wait for one another when strict serialization is needed.

Markdown supports headings, emphasis, lists, tasks, tables, quotes, links, and code blocks through GPUI Base's Markdown renderer. Local PNG, JPEG, GIF, WebP, and SVG images resolve relative to the document, including URL-escaped paths and file URLs. Embedded image data URLs are supported too. Images fit the reading column and appear in reading and comment modes; source mode keeps their Markdown syntax. Links open with the system handler. Remote images are not fetched, and embedded HTML/JavaScript is not a browser surface. Fenced code is syntax highlighted in both reading and source modes. Heading-fragment navigation and live stdin streaming are not implemented.

## Mermaid diagrams

Fenced `mermaid` blocks render as diagrams in reading and comment modes. Press **i** to edit their source like any other Markdown.

```mermaid
flowchart LR
    Read -->|i| Edit
    Edit -->|Esc| Read
    Read -->|m| Comment
    Comment -->|Copy all| Agent
    Comment -->|Esc| Read
```

Rendering runs locally in Rust using [mermaid-rs-renderer](https://github.com/1jehuang/mermaid-rs-renderer), with no browser, JavaScript runtime, or network service. Diagrams follow Ditka's light/dark appearance, fit the reading column, and are cached after background rendering. Flowcharts, sequence, state, class, ER, and pie diagrams are covered by Ditka's tests; other diagram types depend on the renderer's support. This is not full Mermaid.js compatibility. Rendering errors show the original code with an explanation. Large diagrams have preview limits (64 KiB of source, 256 graph nodes, 512 edges, 64 subgraphs); the source remains editable.

Diagrams are static: embedded links and callbacks are not interactive. In comment mode, **click a diagram** to comment on it as a whole; individual labels are not text selections. Source and source-line mapping are preserved.

## Implementation and checks

GPUI Kit 0.12.0 provides the pinned GPUI engine and its Base text primitives; the styled component library is disabled. Markdown is retained and parsed outside rendering, reading uses a virtualized block list, and the source editor is created only when first needed. Styled source uses a local GPUI Rich compatibility copy (see [vendor/README.md](../vendor/README.md)); Markdown bytes remain authoritative, with no rich-text serialization. Code highlighting uses Syntect with a bounded shared cache. The app does not continuously redraw while idle. Release builds use thin LTO. Startup latency and large-document performance have not yet been benchmarked.

```sh
cargo test --no-default-features --lib  # file safety, Unicode search, CLI
cargo test --features ui-tests         # plus real GPUI keyboard/layout workflows
cargo fmt --check
cargo build --release --locked
```

UI tests exercise mode changes, undo, Emacs movement, search, read-only enforcement, saves/conflicts, reload behavior, scroll-position preservation, comment drafts, annotation editing, clipboard export, multiple-window lifetimes, and quit cancellation. They use GPUI's headless test platform; native OS dialogs, IME behavior, and visual appearance need a separate desktop check.
