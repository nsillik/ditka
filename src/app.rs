// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

use crate::source::{self, RichDocumentEvent, RichDocumentView, RichEditor};
use crate::theme::Palette;
use ::gpui_rich::model::source::SourceBuffer;
use ditka::comments::{Anchor, Comment as Annotation, Comments};
use ditka::position::SourceMap;
use ditka::{
    cli::{Appearance, Cli},
    document::Document,
    search,
};
use gpui_kit::{
    base::{
        ElementExt, TestSupportExt,
        input::{self, Input, InputEvent, InputState, Textarea, TextareaState},
        text::{RangeHighlight, RenderedText, TextView, TextViewState},
    },
    prelude::FluentBuilder,
    *,
};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::{ops::Range, path::PathBuf, time::Duration};

gpui_kit::actions!(
    ditka,
    [
        Edit,
        CommentMode,
        AddComment,
        PostComment,
        CopyComments,
        Read,
        Save,
        SaveAs,
        Close,
        Quit,
        NewDocument,
        OpenDocuments,
        NextDocument,
        Find,
        Command,
        Next,
        Previous,
        Down,
        Up,
        PageDown,
        PageUp,
        HalfDown,
        HalfUp,
        Top,
        Bottom,
        Help,
        ToggleTheme,
        ZoomIn,
        ZoomOut,
        ResetZoom,
        Reload,
        #[cfg(target_os = "macos")]
        InstallCommandLineTool
    ]
);

#[cfg(target_os = "macos")]
fn install_command_line_tool(_: &InstallCommandLineTool, window: &mut Window, cx: &mut App) {
    use std::{env, path::Path};

    use crate::macos::{CLI_SOURCE, InstallError, install_cli};
    const COMMAND: &str = "sudo mkdir -p /usr/local/bin && sudo ln -s /Applications/Ditka.app/Contents/MacOS/ditka /usr/local/bin/";

    let source = Path::new(CLI_SOURCE);
    if env::current_exe().as_deref().ok() != Some(source) {
        drop(window.prompt(
            PromptLevel::Warning,
            "Open Ditka from Applications",
            Some("Move Ditka.app to /Applications and open it there to install the command-line tool."),
            &["OK"],
            cx,
        ));
        return;
    }

    let install = cx.background_executor().spawn(async { install_cli() });
    window
        .spawn(cx, async move |cx| {
            let result = install.await;
            let offer_copy = matches!(result, Err(InstallError::Authorization));
            let (level, title, detail): (_, _, String) = match result {
                Ok(()) => (
                    PromptLevel::Info,
                    "Command-line tool installed",
                    "Run ditka --help in Terminal. Add /usr/local/bin to your PATH if needed."
                        .into(),
                ),
                Err(InstallError::Cancelled) => return,
                Err(InstallError::Authorization) => (
                    PromptLevel::Warning,
                    "Could not install with administrator access",
                    "You can copy the install command and run it in Terminal.".into(),
                ),
                Err(InstallError::File(error)) => (
                    PromptLevel::Warning,
                    "Could not install the command-line tool",
                    format!("/usr/local/bin/ditka: {error}"),
                ),
            };
            let buttons: &[&str] = if offer_copy {
                &["Copy Command", "Cancel"]
            } else {
                &["OK"]
            };
            let answer =
                cx.update(|window, cx| window.prompt(level, title, Some(&detail), buttons, cx));
            if offer_copy
                && let Ok(answer) = answer
                && answer.await == Ok(0)
            {
                let _ = cx.update(|_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(COMMAND.into()))
                });
            }
        })
        .detach();
}

pub fn bind_keys(cx: &mut App) {
    source::bind_keys(cx);
    let read = Some("DitkaRead");
    cx.bind_keys([
        KeyBinding::new("m", CommentMode, read),
        KeyBinding::new("c", AddComment, Some("DitkaComment")),
        KeyBinding::new("enter", AddComment, Some("DitkaComment")),
        KeyBinding::new("cmd-enter", PostComment, Some("DitkaCommentInput")),
        KeyBinding::new("ctrl-enter", PostComment, Some("DitkaCommentInput")),
        KeyBinding::new("cmd-shift-c", CopyComments, Some("DitkaComment")),
        KeyBinding::new("cmd-shift-c", CopyComments, Some("DitkaCommentInput")),
        KeyBinding::new("i", Edit, read),
        KeyBinding::new("e", Edit, read),
        KeyBinding::new("j", Down, read),
        KeyBinding::new("k", Up, read),
        KeyBinding::new("down", Down, read),
        KeyBinding::new("up", Up, read),
        KeyBinding::new("ctrl-n", Down, read),
        KeyBinding::new("ctrl-p", Up, read),
        KeyBinding::new("space", PageDown, read),
        KeyBinding::new("b", PageUp, read),
        KeyBinding::new("shift-space", PageUp, read),
        KeyBinding::new("ctrl-v", PageDown, read),
        KeyBinding::new("alt-v", PageUp, read),
        KeyBinding::new("ctrl-f", PageDown, read),
        KeyBinding::new("ctrl-b", PageUp, read),
        KeyBinding::new("pagedown", PageDown, read),
        KeyBinding::new("pageup", PageUp, read),
        KeyBinding::new("ctrl-d", HalfDown, read),
        KeyBinding::new("ctrl-u", HalfUp, read),
        KeyBinding::new("g g", Top, read),
        KeyBinding::new("shift-g", Bottom, read),
        KeyBinding::new("home", Top, read),
        KeyBinding::new("end", Bottom, read),
        KeyBinding::new("alt-<", Top, read),
        KeyBinding::new("alt->", Bottom, read),
        KeyBinding::new("/", Find, read),
        KeyBinding::new("ctrl-s", Find, read),
        KeyBinding::new("n", Next, read),
        KeyBinding::new("shift-n", Previous, read),
        KeyBinding::new(":", Command, read),
        KeyBinding::new("?", Help, read),
        KeyBinding::new("q", Close, read),
        KeyBinding::new("cmd-s", Save, None),
        KeyBinding::new("ctrl-x ctrl-s", Save, None),
        KeyBinding::new("cmd-shift-s", SaveAs, None),
        KeyBinding::new("cmd-w", Close, None),
        KeyBinding::new("cmd-n", NewDocument, None),
        KeyBinding::new("cmd-o", OpenDocuments, None),
        KeyBinding::new("cmd-`", NextDocument, None),
        KeyBinding::new("ctrl-x o", NextDocument, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("ctrl-x ctrl-c", Quit, None),
        KeyBinding::new("cmd-f", Find, read),
        KeyBinding::new("cmd-e", Edit, read),
        KeyBinding::new("cmd-shift-t", ToggleTheme, None),
        KeyBinding::new("cmd-=", ZoomIn, None),
        KeyBinding::new("cmd-+", ZoomIn, None),
        KeyBinding::new("cmd--", ZoomOut, None),
        KeyBinding::new("cmd-0", ResetZoom, None),
        KeyBinding::new("cmd-r", Reload, None),
        KeyBinding::new("ctrl-n", input::MoveDown, Some("Input")),
        KeyBinding::new("ctrl-p", input::MoveUp, Some("Input")),
        KeyBinding::new("ctrl-f", input::MoveRight, Some("Input")),
        KeyBinding::new("ctrl-b", input::MoveLeft, Some("Input")),
        KeyBinding::new("ctrl-a", input::MoveToStartOfLine, Some("Input")),
        KeyBinding::new("ctrl-e", input::MoveToEndOfLine, Some("Input")),
        KeyBinding::new("alt-f", input::MoveToNextWord, Some("Input")),
        KeyBinding::new("alt-b", input::MoveToPreviousWord, Some("Input")),
        KeyBinding::new("ctrl-d", input::Delete, Some("Input")),
        KeyBinding::new("ctrl-h", input::Backspace, Some("Input")),
        KeyBinding::new("ctrl-k", input::DeleteToEndOfLine, Some("Input")),
    ]);
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Read,
    Comment,
    Edit,
    Search,
    Command,
}

struct EditOrigin {
    source: String,
    offset: usize,
    reader_offset: ListOffset,
}

#[derive(Clone, Copy)]
struct SharedAppearance {
    preference: Appearance,
    dark: bool,
}
impl Global for SharedAppearance {}

pub struct Ditka {
    doc: Document,
    reader: Entity<TextViewState>,
    mermaid: crate::mermaid::Mermaid,
    images: crate::images::Images,
    editor: Option<Entity<RichDocumentView>>,
    prompt: Entity<InputState>,
    focus: FocusHandle,
    mode: Mode,
    readonly: bool,
    modified: bool,
    dark: bool,
    appearance: Appearance,
    preferences_path: Option<PathBuf>,
    font_size: f32,
    help: bool,
    notice: Option<String>,
    external_change: bool,
    matches: Vec<Range<usize>>,
    match_index: usize,
    query: String,
    searched: Option<RenderedText>,
    watch_enabled: bool,
    watcher: Option<RecommendedWatcher>,
    _watch_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
    closing: bool,
    close_after_save: bool,
    source_map: Option<SourceMap>,
    edit_origin: Option<EditOrigin>,
    editor_aligned: bool,
    editor_style: Option<(bool, u32)>,
    pending_reader_anchor: Option<(usize, Option<ListOffset>)>,
    transition: u64,
    comments: Comments,
    #[cfg(all(test, feature = "ui-tests"))]
    copy_comments_for_save: fn(&mut Comments, &std::path::Path) -> anyhow::Result<()>,
    comment_input: Entity<TextareaState>,
    comment_draft: Option<Anchor>,
    comment_edit_id: Option<u64>,
    comment_selection: Option<Anchor>,
    active_comment: Option<u64>,
    comments_snapshot: Option<RenderedText>,
    cleared_comments: Option<Vec<Annotation>>,
}

impl Ditka {
    pub(crate) fn document_path(&self) -> Option<&std::path::Path> {
        self.doc.path.as_deref()
    }

    pub(crate) fn show_notice(&mut self, message: String, cx: &mut Context<Self>) {
        self.notice = Some(message);
        cx.notify();
    }

    fn resolve_path(&self, path: &str) -> PathBuf {
        let path = PathBuf::from(path);
        if path.is_absolute() {
            path
        } else {
            self.doc
                .path
                .as_ref()
                .and_then(|p| p.parent())
                .map(PathBuf::from)
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
                .join(path)
        }
    }

    fn open_documents(&mut self, _: &OpenDocuments, _: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Open Markdown documents".into()),
        });
        cx.spawn(async move |this, cx| match paths.await {
            Ok(Ok(Some(paths))) => {
                let _ = cx.update(|cx| crate::session::open_paths(paths, cx));
            }
            Ok(Err(error)) => {
                let _ = this.update(cx, |this, cx| this.show_notice(error.to_string(), cx));
            }
            _ => {}
        })
        .detach();
    }

    pub fn new(doc: Document, cli: Cli, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let preferences_path = ditka::preferences::data_directory()
            .ok()
            .map(|path| path.join("settings.json"));
        let saved = preferences_path
            .as_ref()
            .map(|path| ditka::preferences::load(path))
            .transpose();
        let preference_notice = if cli.theme.is_none() {
            saved
                .as_ref()
                .err()
                .map(|error| format!("Could not load appearance preference: {error}"))
        } else {
            None
        };
        let appearance = cx
            .try_global::<SharedAppearance>()
            .map(|shared| shared.preference)
            .unwrap_or_else(|| {
                cli.theme
                    .unwrap_or_else(|| saved.ok().flatten().unwrap_or_default())
            });
        let dark = match appearance {
            Appearance::Dark => true,
            Appearance::Light => false,
            Appearance::System => matches!(
                window.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        let dark = cx
            .try_global::<SharedAppearance>()
            .map_or(dark, |shared| shared.dark);
        Palette::new(dark).install(dark, cx);
        if !cx.has_global::<SharedAppearance>() {
            cx.set_global(SharedAppearance {
                preference: appearance,
                dark,
            });
        }
        let shared_appearance_subscription =
            cx.observe_global_in::<SharedAppearance>(window, |this, _, cx| {
                let shared = *cx.global::<SharedAppearance>();
                this.appearance = shared.preference;
                this.dark = shared.dark;
                this.highlight(false, cx);
            });
        let focus = cx.focus_handle();
        let reader = cx.new(|cx| TextViewState::markdown(&doc.text, cx).scrollable(true));
        let comments = Comments::load(doc.path.as_deref());
        let comment_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(5)
                .placeholder("What should change?")
        });
        let prompt = cx.new(|cx| InputState::new(window, cx));
        let prompt_subscription =
            cx.subscribe_in(&prompt, window, |this, _, event, window, cx| match event {
                InputEvent::Change if this.mode == Mode::Search => {
                    this.query = this.prompt.read(cx).value().to_string();
                    this.match_index = 0;
                    this.search(true, cx);
                }
                InputEvent::PressEnter { shift, .. } => {
                    if this.mode == Mode::Command {
                        this.run_command(window, cx);
                    } else if this.mode == Mode::Search {
                        this.next_match(*shift, cx);
                    }
                }
                _ => {}
            });
        let reader_subscription = cx.observe_in(&reader, window, |this, _, window, cx| {
            if this.mode == Mode::Comment {
                this.capture_comment_selection(cx);
                let snapshot = this.reader.read(cx).rendered_text();
                if this.comments_snapshot.as_ref() != Some(&snapshot) {
                    this.comments_snapshot = Some(snapshot);
                    this.highlight(false, cx);
                }
            }
            if this.pending_reader_anchor.is_some() {
                this.apply_reader_anchor(window, cx);
            }
            if !this.query.is_empty() {
                let snapshot = this.reader.read(cx).rendered_text();
                if this.searched.as_ref() != Some(&snapshot) {
                    this.search(false, cx);
                }
            }
        });
        let appearance_subscription = cx.observe_window_appearance(window, |this, window, cx| {
            this.system_appearance_changed(window.appearance(), cx);
        });
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |this, cx| this.close(&Close, window, cx))
                .ok();
            false
        });
        crate::session::register(window, cx.weak_entity(), &cli, cx);
        let mut this = Self {
            doc,
            reader,
            mermaid: crate::mermaid::Mermaid::new(cx.entity_id()),
            images: crate::images::Images::default(),
            editor: None,
            prompt,
            focus,
            mode: Mode::Read,
            readonly: cli.readonly,
            modified: false,
            dark,
            appearance,
            preferences_path,
            font_size: 19.,
            help: false,
            notice: preference_notice,
            external_change: false,
            matches: vec![],
            match_index: 0,
            query: String::new(),
            searched: None,
            watch_enabled: !cli.no_watch,
            watcher: None,
            _watch_task: None,
            _subscriptions: vec![
                prompt_subscription,
                reader_subscription,
                appearance_subscription,
                shared_appearance_subscription,
                cx.on_release(|this, cx| this.mermaid.clear(cx)),
            ],
            closing: false,
            close_after_save: false,
            source_map: None,
            edit_origin: None,
            editor_aligned: false,
            editor_style: None,
            pending_reader_anchor: None,
            transition: 0,
            comments,
            #[cfg(all(test, feature = "ui-tests"))]
            copy_comments_for_save: Comments::copy_to,
            comment_input,
            comment_draft: None,
            comment_edit_id: None,
            comment_selection: None,
            active_comment: None,
            comments_snapshot: None,
            cleared_comments: None,
        };
        this.start_watch(window, cx);
        this.focus.focus(window, cx);
        if cli.edit || cli.line.is_some() {
            this.edit(&Edit, window, cx);
            if let Some(line) = cli.line {
                this.transition += 1;
                this.editor.as_ref().unwrap().update(cx, |editor, cx| {
                    let offset = editor
                        .source_buffer()
                        .unwrap()
                        .lines()
                        .get(line as usize - 1)
                        .map_or(source::text(editor).len(), |r| r.start);
                    editor.select_source(offset, offset, cx);
                });
                let transition = this.transition;
                let offset = source::cursor(this.editor.as_ref().unwrap().read(cx));
                cx.on_next_frame(window, move |this, window, cx| {
                    this.align_editor(offset, transition, 3, window, cx)
                });
            }
        }
        this
    }

    fn start_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.watcher = None;
        self._watch_task = None;
        if !self.watch_enabled {
            return;
        }
        let Some(path) = self.doc.path.clone() else {
            return;
        };
        let watched_path = path.clone();
        let (tx, rx) = async_channel::bounded(1);
        let result = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let relevant = match event {
                Ok(event) => {
                    !matches!(event.kind, notify::EventKind::Access(_))
                        && event.paths.iter().any(|p| p == &watched_path)
                }
                Err(_) => true,
            };
            if relevant {
                let _ = tx.try_send(());
            }
        });
        match result.and_then(|mut watcher| {
            watcher.watch(path.parent().unwrap(), RecursiveMode::NonRecursive)?;
            Ok(watcher)
        }) {
            Ok(watcher) => {
                self.watcher = Some(watcher);
                self._watch_task = Some(cx.spawn_in(window, async move |this, cx| {
                    while rx.recv().await.is_ok() {
                        // Coalesce bursts and atomic-renames; no timer runs while idle.
                        cx.background_executor()
                            .timer(Duration::from_millis(180))
                            .await;
                        while rx.try_recv().is_ok() {}
                        if this
                            .update_in(cx, |this, window, cx| this.disk_event(window, cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                }));
            }
            Err(error) => self.notice = Some(format!("File watching unavailable: {error}")),
        }
    }

    fn disk_event(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.doc.disk_changed() {
            Ok(false) => {}
            Ok(true) if !self.modified && self.mode != Mode::Edit => {
                if let Err(error) = self.doc.reload() {
                    self.notice = Some(error.to_string());
                } else {
                    self.refresh_document(window, cx);
                }
                cx.notify();
            }
            Ok(true) => {
                self.external_change = true;
                self.notice = Some(
                    "Changed on disk · your buffer is preserved · save a copy with ⌘⇧S".into(),
                );
                cx.notify();
            }
            Err(error) => {
                self.notice = Some(error.to_string());
                cx.notify();
            }
        }
    }

    fn sync_editor(&mut self, cx: &App) {
        if let Some(editor) = &self.editor {
            self.doc.text = source::text(editor.read(cx)).to_string();
        }
        self.modified = self.doc.dirty();
    }

    fn refresh_document(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.comment_selection = None;
        self.mermaid.retain_source(&self.doc.text, cx);
        self.reader
            .update(cx, |state, cx| state.set_text(&self.doc.text, cx));
        if let Some(editor) = &self.editor {
            editor.update(cx, |state, cx| {
                state.set_source_buffer(SourceBuffer::new(self.doc.text.clone()), cx)
            });
        }
        self.modified = false;
        self.external_change = false;
        self.notice = None;
        cx.notify();
    }

    fn edit(&mut self, _: &Edit, window: &mut Window, cx: &mut Context<Self>) {
        if self.readonly {
            self.notice = Some("Read-only document".into());
            cx.notify();
            return;
        }
        if self.mode == Mode::Edit {
            return;
        }
        self.help = false;
        let offset = self.reader_source_offset(cx);
        self.edit_origin = Some(EditOrigin {
            source: self.doc.text.clone(),
            offset,
            reader_offset: self.reader.read(cx).list_state().logical_scroll_top(),
        });
        self.ensure_source_map();
        self.pending_reader_anchor = None;
        self.transition += 1;
        if self.editor.is_none() {
            let editor =
                cx.new(|cx| source::new(self.doc.text.clone(), self.font_size, self.dark, cx));
            self.editor_style = Some((self.dark, self.font_size.to_bits()));
            self._subscriptions.push(cx.subscribe(
                &editor,
                |this, editor, event: &RichDocumentEvent, cx| {
                    if matches!(event, RichDocumentEvent::SourceEdited { .. }) {
                        this.modified = this.doc.differs_from_saved(source::text(editor.read(cx)));
                        this.notice = None;
                        cx.notify();
                    } else if matches!(event, RichDocumentEvent::SelectionChanged { .. }) {
                        cx.notify();
                    }
                },
            ));
            self.editor = Some(editor);
        }
        self.mode = Mode::Edit;
        self.highlight(false, cx);
        self.editor_aligned = false;
        self.editor.as_ref().unwrap().update(cx, |editor, cx| {
            editor.select_source(offset, offset, cx);
            editor.focus_handle(cx).focus(window, cx);
        });
        let transition = self.transition;
        cx.on_next_frame(window, move |this, window, cx| {
            this.align_editor(offset, transition, 3, window, cx)
        });
        cx.notify();
    }

    fn read(&mut self, _: &Read, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == Mode::Comment {
            self.notice = None;
            self.comment_selection = None;
        }
        if self.mode == Mode::Edit {
            let offset = self.editor_source_offset(cx);
            self.sync_editor(cx);
            let exact = self.edit_origin.take().and_then(|origin| {
                (origin.source == self.doc.text && origin.offset == offset)
                    .then_some(origin.reader_offset)
            });
            self.pending_reader_anchor = Some((offset, exact));
            self.mermaid.retain_source(&self.doc.text, cx);
            self.reader
                .update(cx, |state, cx| state.set_text(&self.doc.text, cx));
        }
        self.transition += 1;
        self.mode = Mode::Read;
        self.highlight(false, cx);
        self.help = false;
        self.focus.focus(window, cx);
        self.apply_reader_anchor(window, cx);
        cx.notify();
    }

    fn ensure_source_map(&mut self) {
        if self
            .source_map
            .as_ref()
            .is_none_or(|map| map.source() != self.doc.text)
        {
            self.source_map = Some(SourceMap::new(&self.doc.text));
        }
    }

    fn reading_columns(&self, cx: &App) -> f32 {
        let width: f32 = self.reader.read(cx).bounds().size.width.into();
        (width / (self.font_size * 0.5)).max(1.)
    }

    fn reader_source_offset(&mut self, cx: &App) -> usize {
        if let Some((offset, _)) = self.pending_reader_anchor {
            return offset;
        }
        self.ensure_source_map();
        let state = self.reader.read(cx);
        let top = state.list_state().logical_scroll_top();
        let height = state
            .list_state()
            .bounds_for_item(top.item_ix)
            .map(|bounds| f32::from(bounds.size.height))
            .unwrap_or(1.)
            .max(1.);
        self.source_map.as_ref().unwrap().offset_at(
            top.item_ix,
            f32::from(top.offset_in_item) / height,
            self.reading_columns(cx),
        )
    }

    fn align_editor(
        &mut self,
        offset: usize,
        transition: u64,
        attempts: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode != Mode::Edit || self.transition != transition {
            return;
        }
        let editor = self.editor.as_ref().unwrap();
        if editor.update(cx, |editor, cx| source::align(editor, cx)) {
            self.editor_aligned = true;
        } else if attempts > 0 {
            cx.on_next_frame(window, move |this, window, cx| {
                this.align_editor(offset, transition, attempts - 1, window, cx)
            });
        }
        cx.notify();
    }

    fn editor_source_offset(&self, cx: &App) -> usize {
        let editor = self.editor.as_ref().unwrap().read(cx);
        if self.editor_aligned {
            source::top_offset(editor)
        } else {
            source::cursor(editor)
        }
    }

    fn apply_reader_anchor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == Mode::Edit || self.reader.read(cx).rendered_text().source() != self.doc.text
        {
            return;
        }
        let Some((offset, exact)) = self.pending_reader_anchor.take() else {
            return;
        };
        self.ensure_source_map();
        let (block, fraction) = self
            .source_map
            .as_ref()
            .unwrap()
            .location(offset, self.reading_columns(cx));
        self.reader
            .read(cx)
            .list_state()
            .scroll_to(exact.unwrap_or(ListOffset {
                item_ix: block,
                offset_in_item: px(0.),
            }));
        if exact.is_none() && fraction > 0. {
            let transition = self.transition;
            cx.on_next_frame(window, move |this, _, cx| {
                if this.mode == Mode::Edit || this.transition != transition {
                    return;
                }
                let list = this.reader.read(cx).list_state();
                if let Some(bounds) = list.bounds_for_item(block) {
                    list.scroll_to(ListOffset {
                        item_ix: block,
                        offset_in_item: bounds.size.height * fraction,
                    });
                    cx.notify();
                }
            });
        }
        cx.notify();
    }

    fn save(&mut self, _: &Save, window: &mut Window, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        if self.doc.path.is_none() {
            self.save_as(&SaveAs, window, cx);
        } else {
            self.save_to_current_path(cx);
        }
    }

    fn save_to_current_path(&mut self, cx: &mut Context<Self>) -> bool {
        self.sync_editor(cx);
        #[cfg(not(all(test, feature = "ui-tests")))]
        let copy_comments = Comments::copy_to;
        #[cfg(all(test, feature = "ui-tests"))]
        let copy_comments = self.copy_comments_for_save;
        let result = self.doc.save().and_then(|()| {
            self.modified = false;
            self.external_change = false;
            copy_comments(&mut self.comments, self.doc.path.as_deref().unwrap())
                .map_err(|error| anyhow::anyhow!("Document saved; comments not saved: {error}"))
        });
        cx.notify();
        match result {
            Ok(()) => {
                self.notice = Some("Saved".into());
                true
            }
            Err(error) => {
                self.notice = Some(error.to_string());
                false
            }
        }
    }

    fn save_as(&mut self, _: &SaveAs, window: &mut Window, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        self.sync_editor(cx);
        let dir = self
            .doc
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
        let prompt = cx.prompt_for_new_path(&dir, Some("note.md"));
        cx.spawn_in(window, async move |this, cx| {
            let response = prompt.await;
            this.update_in(cx, |this, window, cx| {
                match response {
                    Ok(Ok(Some(path))) => {
                        this.sync_editor(cx);
                        match this.doc.save_as_with_preflight(&path, |destination| {
                            crate::session::check_save_as_destination(
                                destination,
                                window.window_handle().window_id(),
                                cx,
                            )?;
                            this.comments.preflight_copy_to(destination)
                        }) {
                            Ok(()) => {
                                this.modified = false;
                                this.external_change = false;
                                this.notice = Some("Saved".into());
                                window.set_window_title(&this.doc.title);
                                this.start_watch(window, cx);
                                if let Err(error) =
                                    this.comments.copy_to(this.doc.path.as_deref().unwrap())
                                {
                                    this.notice = Some(format!(
                                        "Document saved; comments not saved: {error}"
                                    ));
                                    this.close_after_save = false;
                                    crate::session::cancel_quit(cx);
                                }
                                if this.close_after_save {
                                    this.close_after_save = false;
                                    crate::session::finish_close(window, cx);
                                }
                            }
                            Err(error) => this.notice = Some(format!("{error:#}")),
                        }
                    }
                    Ok(Err(error)) => this.notice = Some(error.to_string()),
                    _ => {}
                }
                if this.close_after_save {
                    crate::session::cancel_quit(cx);
                }
                this.close_after_save = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn close(&mut self, _: &Close, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard_comment_draft(window, cx) {
            crate::session::cancel_quit(cx);
            return;
        }
        self.sync_editor(cx);
        if !self.modified && !self.comments.unsaved() {
            crate::session::finish_close(window, cx);
            return;
        }
        if self.closing {
            return;
        }
        self.closing = true;
        let answer = window.prompt(
            PromptLevel::Warning,
            "Keep your changes?",
            Some("This document has unsaved changes or comments."),
            &["Save", "Cancel", "Discard"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            this.update_in(cx, |this, window, cx| {
                this.closing = false;
                match answer {
                    Ok(0) => {
                        if this.doc.path.is_none() {
                            this.close_after_save = true;
                            this.save_as(&SaveAs, window, cx);
                        } else if this.save_to_current_path(cx) {
                            crate::session::finish_close(window, cx);
                        } else {
                            crate::session::cancel_quit(cx);
                        }
                    }
                    Ok(2) => crate::session::finish_close(window, cx),
                    _ => crate::session::cancel_quit(cx),
                }
            })
            .ok();
        })
        .detach();
    }

    fn reload(&mut self, _: &Reload, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_editor(cx);
        if self.modified {
            let answer = window.prompt(
                PromptLevel::Warning,
                "Reload from disk?",
                Some("This discards your unsaved edits."),
                &["Cancel", "Reload"],
                cx,
            );
            cx.spawn_in(window, async move |this, cx| {
                if answer.await == Ok(1) {
                    this.update_in(cx, |this, window, cx| this.reload_now(window, cx))
                        .ok();
                }
            })
            .detach();
        } else {
            self.reload_now(window, cx);
        }
    }
    fn reload_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.doc.reload() {
            Ok(()) => self.refresh_document(window, cx),
            Err(error) => self.notice = Some(error.to_string()),
        }
        cx.notify();
    }

    fn find(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = Mode::Search;
        self.highlight(false, cx);
        self.help = false;
        self.prompt.update(cx, |state, cx| {
            state.set_value(self.query.clone(), window, cx);
            state.select_all(window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }
    fn command(&mut self, _: &Command, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = Mode::Command;
        self.highlight(false, cx);
        self.prompt.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }
    fn open_document(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.guard_comment_draft(window, cx) {
            return;
        }
        if self.comments.unsaved() {
            self.notice = Some("Save this document first to keep its comments".into());
            cx.notify();
            return;
        }
        self.sync_editor(cx);
        if self.modified {
            self.notice = Some("Unsaved changes — save before opening another document".into());
            cx.notify();
            return;
        }
        let path = self.resolve_path(path);
        match Document::open(&path) {
            Ok(doc) => {
                let current = window.window_handle().window_id();
                if let Some(path) = doc.path.as_deref()
                    && let Some((handle, _)) =
                        crate::session::window_for_path(path, Some(current), cx)
                {
                    if let Err(error) = crate::session::activate_window(handle, cx) {
                        self.show_notice(error.to_string(), cx);
                    }
                    return;
                }
                self.comments = Comments::load(doc.path.as_deref());
                self.comment_draft = None;
                self.comment_selection = None;
                self.comment_edit_id = None;
                self.active_comment = None;
                self.comments_snapshot = None;
                self.cleared_comments = None;
                self.doc = doc;
                self.editor = None;
                self.source_map = None;
                self.edit_origin = None;
                self.pending_reader_anchor = None;
                self.transition += 1;
                self.query.clear();
                self.matches.clear();
                self.searched = None;
                self.reader
                    .update(cx, |state, cx| state.clear_range_highlights(cx));
                self.refresh_document(window, cx);
                self.reader
                    .read(cx)
                    .list_state()
                    .scroll_to(ListOffset::default());
                window.set_window_title(&self.doc.title);
                self.start_watch(window, cx);
            }
            Err(error) => self.notice = Some(error.to_string()),
        }
        cx.notify();
    }

    fn run_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let command = self.prompt.read(cx).value().trim().to_owned();
        self.read(&Read, window, cx);
        if let Some(path) = command
            .strip_prefix("e ")
            .map(str::trim)
            .filter(|path| !path.is_empty())
        {
            self.open_document(path, window, cx);
            return;
        }
        if let Some(path) = command
            .strip_prefix("open ")
            .or_else(|| command.strip_prefix("new "))
            .map(str::trim)
            .filter(|path| !path.is_empty())
        {
            let path = self.resolve_path(path);
            cx.defer(move |cx| crate::session::open_paths(vec![path], cx));
            return;
        }
        match command.as_str() {
            "new" => cx.defer(crate::session::new_document),
            "open" => self.open_documents(&OpenDocuments, window, cx),
            "w" => self.save(&Save, window, cx),
            "q" => self.close(&Close, window, cx),
            "wq" | "x" => {
                if self.guard_comment_draft(window, cx) {
                    return;
                }
                if self.readonly {
                    if self.doc.path.is_some() {
                        self.close(&Close, window, cx);
                    }
                } else if self.doc.path.is_none() {
                    self.close_after_save = true;
                    self.save_as(&SaveAs, window, cx);
                } else if self.save_to_current_path(cx) {
                    crate::session::finish_close(window, cx);
                } else {
                    crate::session::cancel_quit(cx);
                }
            }
            "q!" => crate::session::finish_close(window, cx),
            "e" => self.reload(&Reload, window, cx),
            "e!" => self.reload_now(window, cx),
            "help" | "h" => self.help = true,
            "theme" => self.toggle_theme(&ToggleTheme, window, cx),
            "theme light" => self.set_appearance(Appearance::Light, window, cx),
            "theme dark" => self.set_appearance(Appearance::Dark, window, cx),
            "theme system" => self.set_appearance(Appearance::System, window, cx),
            "" => {}
            _ => {
                self.notice = Some(format!(
                    "Unknown command: {command} · try open <path>, new, w, q, e, help, theme"
                ))
            }
        }
        cx.notify();
    }

    fn capture_comment_selection(&mut self, cx: &mut Context<Self>) {
        let reader = self.reader.read(cx);
        if reader.is_selecting() {
            return;
        }
        if let Some(range) = reader.selected_source_range()
            && let Some(anchor) = Anchor::new(
                reader.rendered_text().source(),
                range,
                reader.selected_text(),
            )
        {
            self.comment_selection = Some(anchor);
            cx.notify();
        }
    }

    fn comment_mode(&mut self, _: &CommentMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == Mode::Comment {
            self.read(&Read, window, cx);
            return;
        }
        if self.mode == Mode::Edit {
            self.read(&Read, window, cx);
        }
        self.mode = Mode::Comment;
        self.help = false;
        self.notice = None;
        self.capture_comment_selection(cx);
        self.focus.focus(window, cx);
        if self.comment_draft.is_some() {
            self.comment_input
                .update(cx, |input, cx| input.focus(window, cx));
        }
        self.highlight(false, cx);
        cx.notify();
    }

    fn add_comment(&mut self, _: &AddComment, window: &mut Window, cx: &mut Context<Self>) {
        if self.readonly {
            self.notice = Some("Read-only document".into());
            cx.notify();
            return;
        }
        if self.comment_draft.is_some() {
            return;
        }
        if self.comments.migration_pending() {
            self.notice = self.comments.error.clone();
            cx.notify();
            return;
        }
        self.capture_comment_selection(cx);
        let Some(anchor) = self.comment_selection.clone() else {
            self.notice = Some("Highlight a passage, then press c to comment".into());
            cx.notify();
            return;
        };
        self.comment_draft = Some(anchor);
        self.comment_edit_id = None;
        self.notice = None;
        self.comment_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        self.highlight(false, cx);
    }

    fn comment_diagram(
        &mut self,
        action: &crate::mermaid::CommentDiagram,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode != Mode::Comment || self.readonly || self.comment_draft.is_some() {
            return;
        }
        let snapshot = self.reader.read(cx).rendered_text();
        if snapshot.source() != self.doc.text {
            return;
        }
        let Some(excerpt) = snapshot.source().get(action.range.clone()) else {
            return;
        };
        let Some(anchor) =
            Anchor::new(snapshot.source(), action.range.clone(), excerpt.to_string())
        else {
            return;
        };
        self.reader
            .update(cx, |reader, cx| reader.clear_selection(cx));
        self.comment_selection = Some(anchor);
        self.add_comment(&AddComment, window, cx);
    }

    fn post_comment(&mut self, _: &PostComment, window: &mut Window, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        let body = self.comment_input.read(cx).value().trim().to_string();
        if body.is_empty() {
            self.notice = Some("Write a comment first".into());
            cx.notify();
            return;
        }
        let Some(anchor) = self.comment_draft.clone() else {
            return;
        };
        let id = self.comment_edit_id.unwrap_or_else(|| {
            self.comments
                .entries
                .iter()
                .map(|c| c.id)
                .max()
                .unwrap_or(0)
                + 1
        });
        let comment = Annotation { id, anchor, body };
        let mut entries = self.comments.entries.clone();
        if let Some(existing) = entries.iter_mut().find(|entry| entry.id == id) {
            *existing = comment;
        } else {
            entries.push(comment);
        }
        match self.comments.commit(entries) {
            Ok(()) => {
                self.cleared_comments = None;
                self.cancel_comment(window, cx);
                self.active_comment = Some(id);
                self.comment_selection = None;
                self.reader
                    .update(cx, |state, cx| state.clear_selection(cx));
                self.notice = None;
            }
            Err(error) => self.notice = Some(format!("Could not save comment: {error}")),
        }
        self.highlight(false, cx);
    }

    fn cancel_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.comment_draft = None;
        self.comment_edit_id = None;
        self.comment_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.focus.focus(window, cx);
        self.highlight(false, cx);
    }

    fn guard_comment_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.comment_draft.is_some() && !self.comment_input.read(cx).value().trim().is_empty() {
            if self.mode == Mode::Edit {
                self.read(&Read, window, cx);
            }
            self.mode = Mode::Comment;
            self.notice = Some(if self.comments.migration_pending() {
                "Retry saving the comments before posting your draft, or discard the draft".into()
            } else {
                "Post or discard your comment draft first".into()
            });
            self.comment_input
                .update(cx, |input, cx| input.focus(window, cx));
            self.highlight(false, cx);
            return true;
        }
        false
    }

    fn copy_comments(&mut self, _: &CopyComments, _: &mut Window, cx: &mut Context<Self>) {
        if self.comments.entries.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(
            self.comments.export(&self.doc.title, &self.doc.text),
        ));
        self.notice = Some(format!(
            "Copied {} comments with passages and source lines",
            self.comments.entries.len()
        ));
        cx.notify();
    }

    fn clear_comments(&mut self, copy: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.readonly
            || self.comments.migration_pending()
            || self.comments.entries.is_empty()
            || self.comment_draft.is_some()
        {
            return;
        }
        if copy {
            self.copy_comments(&CopyComments, window, cx);
        }
        let previous = self.comments.entries.clone();
        match self.comments.commit(vec![]) {
            Ok(()) => {
                self.cleared_comments = Some(previous);
                self.active_comment = None;
                self.comment_selection = None;
                self.reader
                    .update(cx, |reader, cx| reader.clear_selection(cx));
                self.notice = Some(
                    if copy {
                        "Copied and cleared comments"
                    } else {
                        "Cleared comments"
                    }
                    .into(),
                );
            }
            Err(error) => {
                self.notice = Some(format!(
                    "{}Could not clear comments: {error}",
                    if copy { "Copied. " } else { "" }
                ))
            }
        }
        self.highlight(false, cx);
    }

    fn undo_clear_comments(&mut self, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        let Some(previous) = self.cleared_comments.clone() else {
            return;
        };
        match self.comments.commit(previous) {
            Ok(()) => {
                self.cleared_comments = None;
                self.notice = Some("Comments restored".into());
            }
            Err(error) => self.notice = Some(format!("Could not restore comments: {error}")),
        }
        self.highlight(false, cx);
    }

    fn select_comment(&mut self, id: u64, cx: &mut Context<Self>) {
        self.active_comment = Some(id);
        if let Some(comment) = self.comments.entries.iter().find(|c| c.id == id) {
            self.reader.update(cx, |state, cx| {
                let snapshot = state.rendered_text();
                if let Some(source_range) = comment.anchor.resolve(snapshot.source())
                    && let Some(range) = snapshot.range_for_source(source_range)
                {
                    let _ = state.reveal_range(range, cx);
                }
            });
        }
        self.highlight(false, cx);
    }

    fn edit_comment(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.readonly || self.comments.migration_pending() || self.comment_draft.is_some() {
            return;
        }
        if let Some(comment) = self.comments.entries.iter().find(|c| c.id == id) {
            self.comment_draft = Some(comment.anchor.clone());
            self.comment_edit_id = Some(id);
            self.comment_input.update(cx, |input, cx| {
                input.set_value(comment.body.clone(), window, cx);
                input.focus(window, cx);
            });
        }
        self.select_comment(id, cx);
    }

    fn delete_comment(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        let entries = self
            .comments
            .entries
            .iter()
            .filter(|c| c.id != id)
            .cloned()
            .collect();
        match self.comments.commit(entries) {
            Ok(()) => self.cleared_comments = None,
            Err(error) => self.notice = Some(format!("Could not delete comment: {error}")),
        }
        self.highlight(false, cx);
    }

    fn comment_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::new(self.dark);
        let source = self.reader.read(cx).rendered_text();
        let draft = self.comment_draft.is_some();
        let can_write = !self.readonly && !self.comments.migration_pending();
        div()
            .id("comments-panel")
            .test_support()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .w(px(280.))
            .h_full()
            .flex_shrink_0()
            .pl(px(22.))
            .border_l_1()
            .border_color(p.faint)
            .flex()
            .flex_col()
            .gap(px(18.))
            .text_size(px(13.))
            .line_height(relative(1.5))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(format!("Comments · {}", self.comments.entries.len()))
                    .when(!self.comments.entries.is_empty(), |d| {
                        d.child(
                            div()
                                .id("copy-comments")
                                .cursor_pointer()
                                .text_color(p.accent)
                                .child("Copy all")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.copy_comments(&CopyComments, window, cx)
                                })),
                        )
                    }),
            )
            .when(!self.comments.entries.is_empty() && !draft && can_write, |d| d.child(
                div().flex().justify_between().text_size(px(12.)).text_color(p.muted)
                    .child(div().id("clear-comments").test_support().cursor_pointer().child("Clear all")
                        .on_click(cx.listener(|this, _, window, cx| this.clear_comments(false, window, cx))))
                    .child(div().id("copy-clear-comments").test_support().cursor_pointer().text_color(p.accent).child("Copy & clear")
                        .on_click(cx.listener(|this, _, window, cx| this.clear_comments(true, window, cx))))
            ))
            .when(self.cleared_comments.is_some() && can_write, |d| d.child(
                div().flex().justify_between().text_size(px(12.)).text_color(p.muted)
                    .child("Comments cleared")
                    .child(div().id("undo-clear-comments").test_support().cursor_pointer().text_color(p.accent).child("Undo")
                        .on_click(cx.listener(|this, _, _, cx| this.undo_clear_comments(cx))))
            ))
            .when_some(self.comments.error.clone(), |d, error| {
                d.child(div().text_color(p.accent).child(error))
            })
            .when(!draft && can_write, |d| {
                d.child(
                    div()
                        .id("add-comment")
                        .test_support()
                        .keep_text_selection("comment-button-selection")
                        .cursor_pointer()
                        .text_color(p.accent)
                        .child("＋ Comment on highlight  ↵")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.add_comment(&AddComment, window, cx)
                        })),
                )
            })
            .when_some(self.comment_draft.as_ref(), |d, anchor| {
                d.child(
                    div()
                        .id("comment-composer")
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .p(px(12.))
                        .bg(p.code)
                        .rounded(px(5.))
                        .child(
                            div()
                                .max_h(px(74.))
                                .overflow_hidden()
                                .text_color(p.muted)
                                .child(anchor.excerpt.clone()),
                        )
                        .child(Textarea::new(&self.comment_input))
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .text_size(px(11.))
                                .child(
                                    div()
                                        .id("discard-comment")
                                        .cursor_pointer()
                                        .text_color(p.muted)
                                        .child("Discard")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.cancel_comment(window, cx)
                                        })),
                                )
                                .when(can_write, |d| d.child(
                                    div()
                                        .id("post-comment")
                                        .cursor_pointer()
                                        .text_color(p.accent)
                                        .child("Save  ⌘↵")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.post_comment(&PostComment, window, cx)
                                        })),
                                )),
                        ),
                )
            })
            .child(
                div()
                    .id("comment-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .when(self.comments.entries.is_empty() && !draft && can_write, |d| {
                        d.child(div().text_color(p.muted).child(
                            "Highlight a passage, then press c or click above. Copy your notes together for your agent.",
                        ))
                    })
                    .children(self.comments.entries.iter().map(|comment| {
                        let id = comment.id;
                        let range = comment.anchor.resolve(source.source());
                        let location = range
                            .map(|r| {
                                format!(
                                    "Line {}",
                                    source.source()[..r.start]
                                        .bytes()
                                        .filter(|b| *b == b'\n')
                                        .count()
                                        + 1
                                )
                            })
                            .unwrap_or_else(|| "Passage changed or removed".into());
                        div()
                            .id(("comment", id))
                            .flex_shrink_0()
                            .p(px(12.))
                            .rounded(px(5.))
                            .bg(if self.active_comment == Some(id) {
                                p.code
                            } else {
                                p.paper
                            })
                            .flex()
                            .flex_col()
                            .gap(px(9.))
                            .child(
                                div()
                                    .id(("comment-anchor", id))
                                    .cursor_pointer()
                                    .text_color(p.muted)
                                    .child(div().text_size(px(10.)).mb(px(6.)).child(location))
                                    .child(
                                        div()
                                            .max_h(px(78.))
                                            .overflow_hidden()
                                            .child(comment.anchor.excerpt.clone()),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.select_comment(id, cx)
                                    })),
                            )
                            .child(comment.body.clone())
                            .when(can_write && !draft, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .gap(px(14.))
                                        .text_size(px(11.))
                                        .text_color(p.muted)
                                        .child(
                                            div()
                                                .id(("edit-comment", id))
                                                .cursor_pointer()
                                                .child("Edit")
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.edit_comment(id, window, cx)
                                                    },
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id(("delete-comment", id))
                                                .cursor_pointer()
                                                .child("Delete")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.delete_comment(id, cx)
                                                })),
                                        ),
                                )
                            })
                    })),
            )
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(p.muted)
                    .child(if self.comments.migration_pending() {
                        "Pending comments · ⌘⇧C copy all · Esc to read"
                    } else if self.doc.path.is_none() {
                        "Save the document to keep comments · Esc to read"
                    } else {
                        "Saved privately · ⌘⇧C copy all · Esc to read"
                    }),
            )
    }

    fn search(&mut self, reveal: bool, cx: &mut Context<Self>) {
        let snapshot = self.reader.read(cx).rendered_text();
        self.matches = search::matches(snapshot.as_str(), &self.query);
        self.searched = Some(snapshot);
        self.match_index = self.match_index.min(self.matches.len().saturating_sub(1));
        self.highlight(reveal, cx);
    }
    fn highlight(&mut self, reveal: bool, cx: &mut Context<Self>) {
        let palette = Palette::new(self.dark);
        self.reader.update(cx, |state, cx| {
            let mut highlights: Vec<_> = self
                .matches
                .iter()
                .enumerate()
                .map(|(ix, range)| {
                    RangeHighlight::new(
                        range.clone(),
                        palette
                            .accent
                            .alpha(if ix == self.match_index { 0.38 } else { 0.16 }),
                    )
                })
                .collect();
            if self.mode == Mode::Comment {
                let snapshot = state.rendered_text();
                for comment in &self.comments.entries {
                    if let Some(source_range) = comment.anchor.resolve(snapshot.source())
                        && let Some(range) = snapshot.range_for_source(source_range)
                    {
                        highlights.push(RangeHighlight::new(
                            range,
                            palette
                                .accent
                                .alpha(if self.active_comment == Some(comment.id) {
                                    0.32
                                } else {
                                    0.17
                                }),
                        ));
                    }
                }
                if let Some(anchor) = &self.comment_draft
                    && let Some(source_range) = anchor.resolve(snapshot.source())
                    && let Some(range) = snapshot.range_for_source(source_range)
                {
                    highlights.push(RangeHighlight::new(range, palette.accent.alpha(0.25)));
                }
            }
            let _ = state.set_range_highlights(highlights, cx);
            if reveal && let Some(range) = self.matches.get(self.match_index) {
                let _ = state.reveal_range(range.clone(), cx);
            }
        });
        cx.notify();
    }
    fn next_match(&mut self, backwards: bool, cx: &mut Context<Self>) {
        if !self.matches.is_empty() {
            self.match_index = (self.match_index
                + if backwards { self.matches.len() - 1 } else { 1 })
                % self.matches.len();
            self.highlight(true, cx);
        }
    }
    fn scroll(&mut self, pixels: f32, cx: &mut Context<Self>) {
        self.reader.read(cx).list_state().scroll_by(px(pixels));
        cx.notify();
    }

    fn scroll_surroundings(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        // The document and comments handle their own wheel events and stop
        // bubbling. Everything else, including header/footer and gutters,
        // scrolls the currently visible document.
        if self.mode == Mode::Edit {
            let delta = event.delta.pixel_delta(px(36.));
            let (x, y) = (f32::from(delta.x), f32::from(delta.y));
            let (delta_x, delta_y) = if event.modifiers.shift && x.abs() < 0.01 {
                (y, 0.)
            } else {
                (x, y)
            };
            if let Some(editor) = &self.editor {
                editor.update(cx, |editor, cx| {
                    editor.dispatch_command(
                        ::gpui_rich::model::command::RichCommand::ScrollBy { delta_x, delta_y },
                        cx,
                    );
                });
            }
        } else {
            self.scroll(-f32::from(event.delta.pixel_delta(px(20.)).y), cx);
        }
    }
    fn toggle_theme(&mut self, _: &ToggleTheme, window: &mut Window, cx: &mut Context<Self>) {
        self.set_appearance(
            if self.dark {
                Appearance::Light
            } else {
                Appearance::Dark
            },
            window,
            cx,
        );
    }

    fn set_appearance(
        &mut self,
        appearance: Appearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.appearance = appearance;
        self.dark = match appearance {
            Appearance::Light => false,
            Appearance::Dark => true,
            Appearance::System => matches!(
                window.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        Palette::new(self.dark).install(self.dark, cx);
        cx.set_global(SharedAppearance {
            preference: appearance,
            dark: self.dark,
        });
        self.highlight(false, cx);
        let saved = self
            .preferences_path
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Application data directory unavailable"))
            .and_then(|path| ditka::preferences::save(path, appearance));
        if let Err(error) = saved {
            self.notice = Some(format!(
                "Appearance changed for this window; could not remember it: {error}"
            ));
        }
        cx.notify();
    }

    fn system_appearance_changed(&mut self, appearance: WindowAppearance, cx: &mut Context<Self>) {
        if self.appearance != Appearance::System {
            return;
        }
        let dark = matches!(
            appearance,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        if self.dark != dark {
            self.dark = dark;
            Palette::new(dark).install(dark, cx);
            cx.set_global(SharedAppearance {
                preference: Appearance::System,
                dark,
            });
            self.highlight(false, cx);
        }
    }

    fn cycle_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_appearance(
            match self.appearance {
                Appearance::System => Appearance::Light,
                Appearance::Light => Appearance::Dark,
                Appearance::Dark => Appearance::System,
            },
            window,
            cx,
        );
    }
    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if self.mode == Mode::Edit && key.modifiers.control && key.key == "k" {
            self.editor
                .as_ref()
                .unwrap()
                .update(cx, |view, cx| source::kill_line(view, cx));
            cx.stop_propagation();
            window.prevent_default();
            return;
        }
        if key.key == "escape" || (key.modifiers.control && (key.key == "[" || key.key == "g")) {
            self.read(&Read, window, cx);
            cx.stop_propagation();
            window.prevent_default();
        }
    }
}

impl Render for Ditka {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = (self.dark, self.font_size.to_bits());
        if self.editor_style != Some(style) {
            if let Some(editor) = &self.editor {
                editor.update(cx, |view, cx| {
                    source::configure(view, self.font_size, self.dark, cx)
                });
                self.editor_style = Some(style);
            }
        }
        let p = Palette::new(self.dark);
        let editing = self.mode == Mode::Edit;
        let commenting = self.mode == Mode::Comment;
        let prompting = matches!(self.mode, Mode::Search | Mode::Command);
        let mode = if editing {
            "SOURCE"
        } else if commenting {
            "COMMENT"
        } else if self.readonly {
            "READ ONLY"
        } else {
            "READ"
        };
        let status = if self.external_change {
            "disk changed"
        } else if self.modified {
            "unsaved"
        } else {
            ""
        };
        let height: f32 = window.viewport_size().height.into();
        let directory = self
            .doc
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
        let image_directory = directory.clone();
        let images = self.images.clone();
        let link_base = url::Url::from_directory_path(directory).ok();
        let root = div();
        #[cfg(target_os = "macos")]
        let root = root.on_action(install_command_line_tool);
        let root = root
            .size_full()
            .flex()
            .flex_col()
            .bg(p.paper)
            .text_color(p.ink)
            .font_family(".SystemUIFont")
            .key_context(if editing {
                "DitkaEdit"
            } else if commenting && self.comment_draft.is_some() {
                "DitkaCommentInput"
            } else if commenting {
                "DitkaRead DitkaComment"
            } else if prompting {
                "DitkaPrompt"
            } else {
                "DitkaRead"
            })
            .track_focus(&self.focus)
            .on_scroll(cx.listener(Self::scroll_surroundings))
            .capture_key_down(cx.listener(Self::key_down))
            .on_action(cx.listener(Self::comment_mode))
            .on_action(cx.listener(Self::add_comment))
            .on_action(cx.listener(Self::comment_diagram))
            .on_action(cx.listener(Self::post_comment))
            .on_action(cx.listener(Self::copy_comments))
            .on_action(cx.listener(Self::edit))
            .on_action(cx.listener(Self::read))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::save_as))
            .on_action(cx.listener(Self::close))
            .on_action(cx.listener(|_, _: &Quit, _, cx| crate::session::quit(cx)))
            .on_action(
                cx.listener(|_, _: &NewDocument, _, cx| cx.defer(crate::session::new_document)),
            )
            .on_action(cx.listener(Self::open_documents))
            .on_action(cx.listener(|_, _: &NextDocument, window, cx| {
                let id = window.window_handle().window_id();
                cx.defer(move |cx| crate::session::next_window(id, cx));
            }))
            .on_action(cx.listener(Self::reload))
            .on_action(cx.listener(Self::find))
            .on_action(cx.listener(Self::command))
            .on_action(cx.listener(Self::toggle_theme))
            .on_action(cx.listener(|this, _: &Next, _, cx| this.next_match(false, cx)))
            .on_action(cx.listener(|this, _: &Previous, _, cx| this.next_match(true, cx)))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.scroll(40., cx)))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.scroll(-40., cx)))
            .on_action(cx.listener(move |this, _: &PageDown, _, cx| this.scroll(height * 0.8, cx)))
            .on_action(cx.listener(move |this, _: &PageUp, _, cx| this.scroll(-height * 0.8, cx)))
            .on_action(cx.listener(move |this, _: &HalfDown, _, cx| this.scroll(height * 0.45, cx)))
            .on_action(cx.listener(move |this, _: &HalfUp, _, cx| this.scroll(-height * 0.45, cx)))
            .on_action(cx.listener(|this, _: &Top, _, cx| {
                this.reader
                    .read(cx)
                    .list_state()
                    .scroll_to(ListOffset::default());
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Bottom, _, cx| {
                this.reader.read(cx).list_state().scroll_to_end();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Help, _, cx| {
                this.help = !this.help;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| {
                this.font_size = (this.font_size + 1.).min(30.);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| {
                this.font_size = (this.font_size - 1.).max(14.);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ResetZoom, _, cx| {
                this.font_size = 19.;
                cx.notify();
            }));
        root.child(
            div().h(px(52.)).flex_shrink_0().pl(px(96.)).pr(px(28.)).flex().items_center().justify_between().text_size(px(11.)).text_color(p.muted)
                .child(div().flex().gap(px(9.)).items_center().overflow_hidden()
                    .child(self.doc.title.clone())
                    .when(self.modified, |d| d.child(div().text_color(p.accent).child("●"))))
                .child(div().id("mode").cursor_pointer().text_color(if editing { p.accent } else { p.muted }).child(mode)
                    .on_click(cx.listener(|this, _, window, cx| { if this.mode == Mode::Edit { this.read(&Read, window, cx); } else { this.edit(&Edit, window, cx); } })))
        ).child(
            div().flex_1().min_h_0().w_full().flex().justify_center().gap(px(24.)).px(px(32.)).pt(px(28.)).pb(px(18.))
                .child(if editing {
                    div().size_full().max_w(px(680.))
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .child(gpui_kit::base::FocusableExt::focus_ring(RichEditor::new(self.editor.as_ref().unwrap()), false)).into_any_element()
                } else {
                    div().h_full().flex_1().min_w_0().max_w(px(680.)).font_family("Charter").font_weight(FontWeight::NORMAL).text_size(px(self.font_size)).line_height(relative(1.6))
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .capture_any_mouse_up(cx.listener(|this, event: &MouseUpEvent, window, cx| {
                            if this.mode == Mode::Comment && event.button == MouseButton::Left {
                                cx.on_next_frame(window, |this, _, cx| this.capture_comment_selection(cx));
                                cx.notify();
                            }
                        }))
                        .child(TextView::new(&self.reader).scrollable(true).style(p.markdown(self.font_size)).size_full()
                            .shared_code_block_highlighter(crate::syntax::highlighter(self.dark))
                            .markdown_extensions(self.mermaid.extensions.clone())
                            .image_source(move |uri| images.resolve(&image_directory, uri))
                            .link(move |link, _| {
                                if url::Url::parse(&link.url).is_err()
                                    && let Some(url) = link_base.as_ref().and_then(|base| base.join(&link.url).ok()) {
                                    Some(link.clone().url(url.to_string()))
                                } else { Some(link.clone()) }
                            }))
                        .into_any_element()
                })
                .when(commenting, |d| d.child(self.comment_panel(cx)))
        ).when(self.help, |d| d.child(
            div().mx(px(28.)).mb(px(12.)).p(px(20.)).rounded(px(6.)).bg(p.code).text_size(px(12.)).line_height(relative(1.9))
                .child("i  edit     m  comment     Esc / C-[ / C-g  read     ⌘S / C-x C-s  save     ⌘⇧S  save as")
                .child(div().child("j / k / C-n / C-p  scroll     Space / b / C-v / M-v  page     gg / G  top / bottom"))
                .child(div().child("/  find     n / N  next / previous     :  command     ⌘R  reload     q  close"))
                .child(div().child("⌘O  open files     ⌘N  new document     ⌘` / C-x o  next window     ⌘Q  quit all"))
                .child(div().child("⌘+ / ⌘− / ⌘0  type size     ⌘⇧T  light / dark     ? / Esc  dismiss"))
                .child(div().text_color(p.muted).child("Source: arrows · C-f/b/n/p · C-a/e · M-f/b · C-k · ⌘Z undo · ⌘⇧Z redo"))
        )).when_some(self.notice.clone(), |d, notice| d.child(
            div().px(px(28.)).pb(px(8.)).text_size(px(12.)).text_color(p.accent).child(notice)
        )).child(
            div().h(px(38.)).flex_shrink_0().px(px(28.)).flex().items_center().justify_between().text_size(px(11.)).text_color(p.muted)
                .child(if prompting {
                    div().flex().items_center().gap(px(8.)).flex_1()
                        .child(if self.mode == Mode::Command { ":" } else { "/" })
                        .child(div().flex_1().h(px(24.)).text_size(px(13.)).child(Input::new(&self.prompt)))
                        .child(if self.mode == Mode::Search { format!("{} / {}", if self.matches.is_empty() { 0 } else { self.match_index + 1 }, self.matches.len()) } else { "Enter to run".into() }).into_any_element()
                } else {
                    div().flex().gap(px(14.))
                        .child(div().id("appearance").test_support().cursor_pointer()
                            .child(match self.appearance { Appearance::Light => "Light", Appearance::Dark => "Dark", Appearance::System => "System" })
                            .on_click(cx.listener(|this, _, window, cx| this.cycle_appearance(window, cx))))
                        .child(status)
                        .when(editing, |d| { let (line, column) = source::cursor_position(self.editor.as_ref().unwrap().read(cx)); d.child(format!("{}:{}", line + 1, column + 1)) })
                        .when(!editing && !self.query.is_empty(), |d| d.child(format!("/{}  ·  {} matches", self.query, self.matches.len())))
                        .into_any_element()
                })
                .when(!prompting, |d| d.child(div().id("help").cursor_pointer().child(if editing || commenting { "esc to read" } else { "?  keys" }).on_click(cx.listener(|this, _, window, cx| {
                    if matches!(this.mode, Mode::Edit | Mode::Comment) { this.read(&Read, window, cx); } else { this.help = !this.help; cx.notify(); }
                }))))
        )
    }
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::{Ditka, Mode, SourceBuffer, bind_keys, source};
    use ::gpui_rich::gpui::view as rich_view;
    use clap::Parser;
    use ditka::{cli::Cli, document::Document};
    use gpui_kit::{AppContext, TestAppContext, VisualTestContext, WindowOptions};

    fn setup(
        cx: &mut TestAppContext,
        readonly: bool,
    ) -> (gpui_kit::Entity<Ditka>, VisualTestContext) {
        let mut args = vec!["ditka", "--no-watch", "--theme", "light"];
        if readonly {
            args.push("--readonly");
        }
        let cli = Cli::parse_from(args);
        let (window, view) = cx.update(|cx| {
            gpui_kit::init(cx);
            bind_keys(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let mut app = Ditka::new(
                        Document::scratch("# Hello\n\nA quiet world.\n".into(), "Test".into()),
                        cli,
                        window,
                        cx,
                    );
                    // Test appearance changes must never write the user's preferences.
                    app.preferences_path = None;
                    app
                })
            })
            .unwrap()
        });
        (view, VisualTestContext::from_window(window, cx))
    }

    #[gpui_kit::test]
    fn opening_multiple_files_keeps_edits_and_closing_is_per_window(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let first_path = dir.path().join("first.md");
        let second_path = dir.path().join("second.md");
        std::fs::write(&first_path, "# First").unwrap();
        std::fs::write(&second_path, "# Second").unwrap();
        let (original, mut first_cx) = setup(cx, false);
        first_cx.simulate_keystrokes("i x escape cmd-o");
        assert!(first_cx.did_prompt_for_paths());
        first_cx.simulate_path_prompt_response(|options| {
            assert!(options.multiple);
            Some(vec![first_path.clone(), second_path.clone()])
        });
        first_cx.run_until_parked();
        first_cx.update(|_, cx| {
            assert_eq!(cx.global::<crate::session::Session>().windows.len(), 3);
            assert!(original.read(cx).modified);
            assert!(original.read(cx).doc.text.contains('x'));
        });
        // Reopening the same canonical path focuses it, without duplicating it.
        first_cx.simulate_keystrokes("cmd-o");
        first_cx.simulate_path_prompt_response(|_| Some(vec![first_path]));
        first_cx.run_until_parked();
        let entry = first_cx.update(|_, cx| {
            let session = cx.global::<crate::session::Session>();
            assert_eq!(session.windows.len(), 3);
            session.windows[1].clone()
        });
        let mut other_cx = VisualTestContext::from_window(entry.handle, &first_cx.cx);
        other_cx.simulate_keystrokes("cmd-w");
        first_cx.update(|_, cx| {
            assert_eq!(cx.windows().len(), 2);
            assert_eq!(cx.global::<crate::session::Session>().windows.len(), 2);
            assert!(original.read(cx).modified);
        });
    }

    #[gpui_kit::test]
    fn quitting_cancels_on_unsaved_window_and_save_closes_only_that_window(
        cx: &mut TestAppContext,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("edited.md");
        std::fs::write(&path, "Original").unwrap();
        let (_, mut original_cx) = setup(cx, false);
        original_cx.update(|_, cx| {
            crate::session::open(
                Document::open(&path).unwrap(),
                crate::session::gui_options(cx),
                cx,
            )
            .unwrap();
        });
        let entry =
            original_cx.update(|_, cx| cx.global::<crate::session::Session>().windows[1].clone());
        let mut other_cx = VisualTestContext::from_window(entry.handle, &original_cx.cx);
        other_cx.simulate_keystrokes("i x escape cmd-q");
        assert!(other_cx.has_pending_prompt());
        other_cx.simulate_prompt_answer("Cancel");
        other_cx.run_until_parked();
        original_cx.update(|_, cx| {
            assert_eq!(cx.windows().len(), 2);
            assert!(!cx.global::<crate::session::Session>().quitting);
        });
        other_cx.simulate_keystrokes("cmd-w");
        other_cx.simulate_prompt_answer("Save");
        other_cx.run_until_parked();
        original_cx.update(|_, cx| assert_eq!(cx.windows().len(), 1));
        assert!(std::fs::read_to_string(path).unwrap().contains('x'));
    }

    #[gpui_kit::test]
    fn new_windows_have_independent_buffers_and_share_appearance(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (original, mut first_cx) = setup(cx, false);
        first_cx.simulate_keystrokes("cmd-n");
        let entry =
            first_cx.update(|_, cx| cx.global::<crate::session::Session>().windows[1].clone());
        let mut other_cx = VisualTestContext::from_window(entry.handle, &first_cx.cx);
        other_cx.simulate_keystrokes("h i");
        other_cx.update(|window, cx| {
            entry
                .view
                .update(cx, |app, cx| {
                    app.preferences_path = Some(dir.path().join("settings.json"));
                    app.set_appearance(ditka::cli::Appearance::Dark, window, cx);
                })
                .unwrap()
        });
        other_cx.run_until_parked();
        first_cx.update(|_, cx| {
            assert!(original.read(cx).dark);
            assert!(!original.read(cx).modified);
            assert_eq!(original.read(cx).doc.text, "# Hello\n\nA quiet world.\n");
            let other = entry.view.upgrade().unwrap();
            assert_eq!(
                other
                    .read(cx)
                    .editor
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .source_buffer()
                    .unwrap()
                    .text(),
                "hi"
            );
        });
    }

    #[gpui_kit::test]
    fn appearance_control_persists_and_applies_to_every_mode(cx: &mut TestAppContext) {
        use ditka::cli::Appearance;
        use gpui_kit::{
            WindowAppearance,
            base::{Theme, ThemeAppearance},
            test::TestWindowExt,
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let (view, mut cx) = setup(cx, false);
        cx.update(|_, cx| view.update(cx, |app, _| app.preferences_path = Some(path.clone())));
        settle_frames(&mut cx);
        cx.update(|window, cx| window.click("appearance", cx));
        cx.update(|_, cx| {
            assert!(view.read(cx).dark);
            assert_eq!(cx.global::<Theme>().appearance, ThemeAppearance::Dark);
        });
        assert_eq!(ditka::preferences::load(&path).unwrap(), Appearance::Dark);
        cx.simulate_keystrokes("i cmd-shift-t");
        cx.update(|_, cx| {
            assert!(view.read(cx).mode == Mode::Edit);
            assert!(!view.read(cx).dark);
            assert_eq!(cx.global::<Theme>().appearance, ThemeAppearance::Light);
        });
        cx.simulate_keystrokes("escape m cmd-shift-t");
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            assert!(view.read(cx).mode == Mode::Comment);
            assert!(view.read(cx).dark);
        });
        cx.update(|window, cx| window.click("appearance", cx)); // Dark -> System
        assert_eq!(ditka::preferences::load(&path).unwrap(), Appearance::System);
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                app.system_appearance_changed(WindowAppearance::Dark, cx);
                assert!(app.dark);
                app.system_appearance_changed(WindowAppearance::Light, cx);
                assert!(!app.dark);
                app.set_appearance(Appearance::Dark, window, cx);
                app.system_appearance_changed(WindowAppearance::Light, cx);
                assert!(app.dark, "explicit preference ignores system changes");
                assert!(!app.modified);
            })
        });
    }

    #[gpui_kit::test]
    fn clear_and_copy_clear_have_working_undo(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;
        let (view, mut cx) = setup(cx, false);
        cx.update(|_, cx| {
            view.update(cx, |app, _| {
                app.comments
                    .commit(vec![super::Annotation {
                        id: 1,
                        anchor: super::Anchor::new(&app.doc.text, 2..7, "Hello".into()).unwrap(),
                        body: "Use a more specific heading".into(),
                    }])
                    .unwrap();
            })
        });
        cx.simulate_keystrokes("m");
        settle_frames(&mut cx);
        cx.update(|window, cx| {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                "Existing clipboard".into(),
            ));
            window.click("clear-comments", cx);
        });
        settle_frames(&mut cx);
        cx.update(|window, cx| {
            assert!(view.read(cx).comments.entries.is_empty());
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                "Existing clipboard"
            );
            window.click("undo-clear-comments", cx);
        });
        settle_frames(&mut cx);
        cx.update(|window, cx| {
            assert_eq!(view.read(cx).comments.entries.len(), 1);
            window.click("copy-clear-comments", cx);
        });
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            assert!(view.read(cx).comments.entries.is_empty());
            let copied = cx.read_from_clipboard().unwrap().text().unwrap();
            assert!(copied.contains("> Hello"));
            assert!(copied.contains("Use a more specific heading"));
        });
        cx.simulate_keystrokes("escape m");
        settle_frames(&mut cx);
        cx.update(|window, cx| window.click("undo-clear-comments", cx));
        cx.update(|_, cx| {
            assert_eq!(view.read(cx).comments.entries.len(), 1);
            assert!(!view.read(cx).modified);
        });
    }

    #[gpui_kit::test]
    fn mouse_highlight_survives_clicking_comment_button(cx: &mut TestAppContext) {
        use gpui_kit::{point, px, test::TestWindowExt};
        let (view, mut cx) = setup(cx, false);
        cx.simulate_keystrokes("m");
        settle_frames(&mut cx);
        cx.update(|window, cx| {
            let texts = gpui_kit::base::test_support::texts(window);
            let bounds = texts
                .iter()
                .find(|text| text.text() == "A quiet world.")
                .expect("paragraph drawn")
                .bounds();
            window.drag(
                point(bounds.left() + px(1.), bounds.center().y),
                point(bounds.right() - px(1.), bounds.center().y),
                cx,
            );
        });
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            assert!(
                view.read(cx)
                    .comment_selection
                    .as_ref()
                    .unwrap()
                    .quote
                    .contains("quiet")
            )
        });
        cx.update(|window, cx| window.click("add-comment", cx));
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            assert!(
                view.read(cx)
                    .comment_draft
                    .as_ref()
                    .unwrap()
                    .quote
                    .contains("quiet")
            )
        });
    }

    #[gpui_kit::test]
    fn comments_attach_to_selection_copy_and_survive_mode_changes(cx: &mut TestAppContext) {
        let (view, mut cx) = setup(cx, false);
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            view.read(cx)
                .reader
                .clone()
                .update(cx, |reader, cx| reader.select_all(cx));
        });
        cx.simulate_keystrokes("m c");
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert!(app.mode == Mode::Comment);
            assert_eq!(app.comment_draft.as_ref().unwrap().quote, app.doc.text);
        });
        // Reader modal bindings must not intercept ordinary comment typing.
        cx.simulate_keystrokes("j k m space i");
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.comment_input.read(cx).value().as_str(), "jkm i");
            assert!(app.mode == Mode::Comment);
        });
        cx.simulate_keystrokes("cmd-enter");
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.comments.entries.len(), 1);
            assert!(app.comment_draft.is_none());
            assert!(!app.modified);
        });
        cx.simulate_keystrokes("cmd-shift-c");
        cx.update(|_, cx| {
            let copied = cx.read_from_clipboard().unwrap().text().unwrap();
            assert!(copied.contains("# Comments on Test"));
            assert!(copied.contains("> Hello"));
            assert!(copied.contains("jkm i"));
            assert!(copied.contains("lines 1–3"));
        });
        cx.simulate_keystrokes("escape");
        settle_frames(&mut cx);
        cx.update(|window, _| {
            use gpui_kit::test::TestWindowExt;
            assert!(window.try_find("comments-panel").is_none());
        });
        cx.simulate_keystrokes("i");
        settle_frames(&mut cx);
        cx.update(|window, _| {
            use gpui_kit::test::TestWindowExt;
            assert!(window.try_find("comments-panel").is_none());
        });
        cx.simulate_keystrokes("escape m");
        settle_frames(&mut cx);
        cx.update(|window, _| {
            use gpui_kit::test::TestWindowExt;
            assert!(window.try_find("comments-panel").is_some());
        });
        cx.update(|_, cx| {
            assert!(view.read(cx).mode == Mode::Comment);
            assert_eq!(view.read(cx).comments.entries.len(), 1);
        });
        // Editing/deleting an annotation does not touch the Markdown.
        cx.update(|window, cx| view.update(cx, |app, cx| app.edit_comment(1, window, cx)));
        cx.update(|window, cx| {
            view.read(cx)
                .comment_input
                .clone()
                .update(cx, |input, cx| input.set_value("Revised note", window, cx))
        });
        cx.simulate_keystrokes("cmd-enter");
        cx.update(|_, cx| {
            view.update(cx, |app, cx| {
                assert_eq!(app.comments.entries[0].body, "Revised note");
                app.delete_comment(1, cx);
                assert!(app.comments.entries.is_empty());
                assert!(!app.modified);
            })
        });
    }

    #[gpui_kit::test]
    fn save_as_preflights_destination_comments_and_accepts_a_cleared_store(
        cx: &mut TestAppContext,
    ) {
        use ditka::comments::Comments;
        use std::fs;

        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().canonicalize().unwrap().join("a.md");
        let b = dir.path().canonicalize().unwrap().join("b.md");
        let root = dir.path().join("comments");
        fs::write(&a, "# Hello").unwrap();
        fs::write(&b, "# Hello").unwrap();
        let entry = super::Annotation {
            id: 1,
            anchor: super::Anchor::new("# Hello", 2..7, "Hello".into()).unwrap(),
            body: "Original note".into(),
        };
        let mut original = Comments::load_in(Some(&a), &root);
        original.commit(vec![entry.clone()]).unwrap();
        let mut destination = Comments::load_in(Some(&b), &root);
        destination
            .commit(vec![super::Annotation {
                body: "Destination note".into(),
                ..entry
            }])
            .unwrap();
        fs::remove_file(&b).unwrap();

        let (view, mut cx) = setup(cx, false);
        cx.update(|_, cx| {
            view.update(cx, |app, _| {
                app.doc = Document::open(&a).unwrap();
                app.comments = original;
            })
        });
        cx.simulate_keystrokes("cmd-shift-s");
        cx.simulate_new_path_selection(|_| Some(dir.path().join("b.md")));
        cx.run_until_parked();
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.doc.path.as_ref(), Some(&a));
            assert!(
                app.notice
                    .as_deref()
                    .unwrap()
                    .contains("already has comments")
            );
        });
        assert!(!b.exists());
        assert_eq!(
            Comments::load_in(Some(&a), &root).entries[0].body,
            "Original note"
        );
        assert_eq!(
            Comments::load_in(Some(&b), &root).entries[0].body,
            "Destination note"
        );

        destination.commit(vec![]).unwrap();
        cx.simulate_keystrokes("cmd-shift-s");
        cx.simulate_new_path_selection(|_| Some(b.clone()));
        cx.run_until_parked();
        cx.update(|_, cx| {
            view.update(cx, |app, cx| {
                assert_eq!(app.doc.path.as_ref(), Some(&b));
                assert_eq!(app.comments.entries[0].body, "Original note");
                app.delete_comment(1, cx);
                assert!(app.comments.entries.is_empty());
            })
        });
        assert_eq!(fs::read_to_string(&b).unwrap(), "# Hello");
        assert_eq!(
            Comments::load_in(Some(&a), &root).entries[0].body,
            "Original note"
        );
        assert!(Comments::load_in(Some(&b), &root).entries.is_empty());
    }

    #[cfg(unix)]
    #[gpui_kit::test]
    fn failed_save_as_comment_write_keeps_notes_until_close_save_can_retry(
        cx: &mut TestAppContext,
    ) {
        use ditka::comments::Comments;
        use std::{fs, os::unix::fs::symlink};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap().join("saved.md");
        let root = dir.path().join("comments");
        // The store appears absent when read, but creating its directory will fail.
        symlink(dir.path().join("missing"), &root).unwrap();
        let (view, mut cx) = setup(cx, false);
        cx.update(|_, cx| {
            view.update(cx, |app, _| {
                app.comments = Comments::load_in(None, &root);
                app.comments
                    .commit(vec![super::Annotation {
                        id: 1,
                        anchor: super::Anchor::new(&app.doc.text, 2..7, "Hello".into()).unwrap(),
                        body: "Unsaved note".into(),
                    }])
                    .unwrap();
            })
        });
        cx.simulate_keystrokes("cmd-shift-s");
        cx.simulate_new_path_selection(|_| Some(path.clone()));
        cx.run_until_parked();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# Hello\n\nA quiet world.\n"
        );
        cx.update(|_, cx| {
            view.update(cx, |app, cx| {
                assert_eq!(app.doc.path.as_ref(), Some(&path));
                assert!(!app.modified);
                assert!(
                    app.notice
                        .as_deref()
                        .unwrap()
                        .contains("comments not saved")
                );
                assert!(app.comments.migration_pending());
                app.delete_comment(1, cx);
                assert_eq!(app.comments.entries[0].body, "Unsaved note");
            })
        });

        cx.simulate_keystrokes("cmd-w");
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Save");
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert_eq!(cx.windows().len(), 1);
            assert!(view.read(cx).comments.unsaved());
        });
        fs::remove_file(&root).unwrap();
        cx.simulate_keystrokes("cmd-w");
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Save");
        cx.run_until_parked();
        assert!(cx.cx.update(|cx| cx.windows().is_empty()));
        assert_eq!(
            Comments::load_in(Some(&path), &root).entries[0].body,
            "Unsaved note"
        );
    }

    #[gpui_kit::test]
    fn unfinished_comment_is_kept_when_leaving_mode(cx: &mut TestAppContext) {
        let (view, mut cx) = setup(cx, false);
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            view.read(cx)
                .reader
                .clone()
                .update(cx, |reader, cx| reader.select_all(cx))
        });
        cx.simulate_keystrokes("m c x escape");
        cx.update(|_, cx| {
            assert!(view.read(cx).mode == Mode::Read);
            assert_eq!(view.read(cx).comment_input.read(cx).value().as_str(), "x");
        });
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                assert!(app.guard_comment_draft(window, cx));
                assert!(app.mode == Mode::Comment);
            })
        });
        cx.simulate_keystrokes("cmd-enter");
        cx.update(|_, cx| assert_eq!(view.read(cx).comments.entries.len(), 1));
    }

    #[gpui_kit::test]
    fn closing_from_source_restores_draft_with_updated_reader_and_export(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;

        let (view, mut cx) = setup(cx, false);
        let original = "# Hello\n\nA quiet world.\n";
        let added_line = "Introduction\n";
        let edited = format!("{added_line}{original}");
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            view.read(cx)
                .reader
                .clone()
                .update(cx, |reader, cx| reader.select_all(cx));
        });
        cx.simulate_keystrokes("m c n o t e escape i");
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(added_line.into()))
        });
        cx.simulate_keystrokes("ctrl-a cmd-v");
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert!(app.mode == Mode::Edit);
            assert_eq!(source::text(app.editor.as_ref().unwrap().read(cx)), edited);
        });

        cx.simulate_keystrokes("cmd-w");
        settle_frames(&mut cx);
        cx.update(|window, cx| {
            let app = view.read(cx);
            assert!(app.mode == Mode::Comment);
            assert!(window.try_find("comments-panel").is_some());
            let snapshot = app.reader.read(cx).rendered_text();
            assert_eq!(snapshot.source(), edited);
            assert!(snapshot.as_str().starts_with("Introduction"));
            assert_eq!(app.doc.text, edited);
            assert!(app.modified);
            assert_eq!(app.comment_draft.as_ref().unwrap().quote, original);
            assert_eq!(app.comment_input.read(cx).value().as_str(), "note");
        });
        cx.simulate_keystrokes("cmd-enter cmd-shift-c");
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert!(app.comment_draft.is_none());
            assert_eq!(app.comments.entries[0].body, "note");
            let copied = cx.read_from_clipboard().unwrap().text().unwrap();
            assert!(copied.contains("## 1. lines 2–4\n"));
        });

        cx.simulate_keystrokes("escape i cmd-z escape");
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.reader.read(cx).rendered_text().source(), original);
            assert_eq!(app.doc.text, original);
            assert!(!app.modified);
        });
    }

    #[gpui_kit::test]
    fn read_only_comments_cannot_be_added(cx: &mut TestAppContext) {
        let (view, mut cx) = setup(cx, true);
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            view.read(cx)
                .reader
                .clone()
                .update(cx, |reader, cx| reader.select_all(cx))
        });
        cx.simulate_keystrokes("m c");
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert!(app.mode == Mode::Comment);
            assert!(app.comment_draft.is_none());
            assert!(app.comments.entries.is_empty());
        });
    }

    #[gpui_kit::test]
    fn keyboard_mode_transition_and_undo(cx: &mut TestAppContext) {
        let (view, mut cx) = setup(cx, false);
        cx.simulate_keystrokes("i");
        cx.update(|_, cx| assert!(view.read(cx).mode == Mode::Edit));
        cx.simulate_keystrokes("x");
        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert!(app.mode == Mode::Read);
            assert!(app.doc.text.contains('x'));
            assert!(app.modified);
        });
        cx.simulate_keystrokes("i cmd-z escape");
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.doc.text, "# Hello\n\nA quiet world.\n");
            assert!(!app.modified);
        });
    }

    #[gpui_kit::test]
    fn read_only_blocks_editor(cx: &mut TestAppContext) {
        let (view, mut cx) = setup(cx, true);
        cx.simulate_keystrokes("i");
        cx.update(|_, cx| {
            assert!(view.read(cx).mode == Mode::Read);
            assert!(view.read(cx).editor.is_none());
        });
    }

    #[gpui_kit::test]
    fn search_and_emacs_escape(cx: &mut TestAppContext) {
        let (view, mut cx) = setup(cx, false);
        cx.run_until_parked();
        cx.simulate_keystrokes("/ w o r l d");
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert!(app.mode == Mode::Search);
            assert_eq!(app.query, "world");
            assert_eq!(app.matches.len(), 1);
        });
        cx.simulate_keystrokes("ctrl-g");
        cx.update(|_, cx| assert!(view.read(cx).mode == Mode::Read));
    }

    #[gpui_kit::test]
    fn emacs_movement_does_not_trigger_reader_keys(cx: &mut TestAppContext) {
        let (view, mut cx) = setup(cx, false);
        cx.simulate_keystrokes("i ctrl-e x escape");
        cx.update(|_, cx| assert!(view.read(cx).doc.text.starts_with("# Hellox\n")));
    }
    #[gpui_kit::test]
    fn saving_from_source_and_external_conflict(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        std::fs::write(&path, "first").unwrap();
        let (view, mut cx) = setup(cx, false);
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                app.doc = Document::open(&path).unwrap();
                app.refresh_document(window, cx);
            })
        });
        cx.simulate_keystrokes("i ctrl-e x ctrl-x ctrl-s");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "firstx");
        cx.simulate_keystrokes("y");
        std::fs::write(&path, "agent changed this").unwrap();
        cx.simulate_keystrokes("cmd-s escape");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "agent changed this"
        );
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.doc.text, "firstxy");
            assert!(app.modified);
            assert!(app.notice.as_deref().unwrap().contains("changed on disk"));
        });
    }

    #[gpui_kit::test]
    fn write_quit_keeps_clean_buffer_open_on_save_conflict(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        let (view, mut window_cx) = setup(cx, false);
        window_cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                app.doc = Document::open(&path).unwrap();
                app.refresh_document(window, cx);
            })
        });
        std::fs::write(&path, "External content").unwrap();

        for keys in [": w q enter", ": x enter"] {
            window_cx.simulate_keystrokes(keys);
            cx.update(|cx| assert_eq!(cx.windows().len(), 1, "{keys}"));
            window_cx.update(|_, cx| {
                let app = view.read(cx);
                assert!(!app.modified);
                assert!(app.notice.as_deref().unwrap().contains("changed on disk"));
            });
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "External content");
        }

        window_cx.simulate_keystrokes(": e enter i ctrl-e x escape : w q enter");
        cx.update(|cx| assert!(cx.windows().is_empty()));
        assert_eq!(std::fs::read_to_string(path).unwrap(), "External contentx");
    }

    #[gpui_kit::test]
    fn write_quit_keeps_comments_in_memory_when_migration_fails(cx: &mut TestAppContext) {
        use super::{Anchor, Annotation};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        let markdown = "# Hello\n\nA quiet world.\n";
        std::fs::write(&path, markdown).unwrap();
        let (view, mut window_cx) = setup(cx, false);
        window_cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                app.comments
                    .commit(vec![Annotation {
                        id: 1,
                        anchor: Anchor::new(markdown, 2..7, "Hello".into()).unwrap(),
                        body: "In-memory comment".into(),
                    }])
                    .unwrap();
                // The Markdown already has a path, but its comments still need to migrate.
                app.doc = Document::open(&path).unwrap();
                app.copy_comments_for_save = |_, _| anyhow::bail!("Comment store is unavailable");
                app.refresh_document(window, cx);
            })
        });

        for keys in [": w q enter", ": x enter"] {
            window_cx.simulate_keystrokes(keys);
            cx.update(|cx| assert_eq!(cx.windows().len(), 1, "{keys}"));
            window_cx.update(|_, cx| {
                let app = view.read(cx);
                assert!(!app.modified);
                assert_eq!(
                    app.notice.as_deref(),
                    Some("Document saved; comments not saved: Comment store is unavailable")
                );
                assert!(app.comments.unsaved());
                assert_eq!(app.comments.entries[0].body, "In-memory comment");
            });
            assert_eq!(std::fs::read_to_string(&path).unwrap(), markdown);
        }
    }

    #[gpui_kit::test]
    fn write_quit_cancellation_clears_deferred_close(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        let (view, mut window_cx) = setup(cx, false);
        window_cx.simulate_keystrokes("i ctrl-e x escape");

        for keys in [": w q enter", ": x enter"] {
            window_cx.simulate_keystrokes(keys);
            assert!(window_cx.did_prompt_for_new_path());
            window_cx.update(|_, cx| assert!(view.read(cx).close_after_save));
            window_cx.simulate_new_path_selection(|_| None);
            window_cx.run_until_parked();
            cx.update(|cx| assert_eq!(cx.windows().len(), 1, "{keys}"));
            window_cx.update(|_, cx| {
                let app = view.read(cx);
                assert!(!app.close_after_save);
                assert!(app.doc.path.is_none());
                assert!(app.modified);
                assert!(app.doc.text.starts_with("# Hellox\n"));
            });
        }

        window_cx.simulate_keystrokes(": w enter");
        window_cx.simulate_new_path_selection(|_| Some(path.clone()));
        window_cx.run_until_parked();
        cx.update(|cx| assert_eq!(cx.windows().len(), 1));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "# Hellox\n\nA quiet world.\n"
        );

        window_cx.simulate_keystrokes(": x enter");
        cx.update(|cx| assert!(cx.windows().is_empty()));
    }

    #[gpui_kit::test]
    fn reload_event_updates_reader_but_protects_edits(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        std::fs::write(&path, "first").unwrap();
        let (view, mut cx) = setup(cx, false);
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                app.doc = Document::open(&path).unwrap();
                app.refresh_document(window, cx);
            })
        });
        std::fs::write(&path, "second").unwrap();
        cx.update(|window, cx| view.update(cx, |app, cx| app.disk_event(window, cx)));
        cx.run_until_parked();
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.doc.text, "second");
            assert!(
                app.reader
                    .read(cx)
                    .rendered_text()
                    .as_str()
                    .contains("second")
            );
            assert!(!app.modified);
        });
        cx.simulate_keystrokes("i ctrl-e x escape");
        std::fs::write(&path, "third").unwrap();
        cx.update(|window, cx| view.update(cx, |app, cx| app.disk_event(window, cx)));
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.doc.text, "secondx");
            assert!(app.external_change);
        });
    }

    #[gpui_kit::test]
    fn reader_scroll_position_survives_mode_switch(cx: &mut TestAppContext) {
        let (view, mut cx) = setup(cx, false);
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                app.doc = Document::scratch(
                    (0..100)
                        .map(|i| format!("## Section {i}\n\nA paragraph with some words.\n\n"))
                        .collect(),
                    "Long report".into(),
                );
                app.refresh_document(window, cx);
            })
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("space space");
        let before = cx.update(|_, cx| {
            view.read(cx)
                .reader
                .read(cx)
                .list_state()
                .logical_scroll_top()
        });
        assert!(
            before.item_ix > 0,
            "offset={before:?}, count={}, bounds={:?}",
            cx.update(|_, cx| view.read(cx).reader.read(cx).list_state().item_count()),
            cx.update(|_, cx| view.read(cx).reader.read(cx).bounds())
        );
        cx.simulate_keystrokes("i escape");
        cx.run_until_parked();
        let after = cx.update(|_, cx| {
            view.read(cx)
                .reader
                .read(cx)
                .list_state()
                .logical_scroll_top()
        });
        assert_eq!(before.item_ix, after.item_ix);
        cx.simulate_keystrokes("g g");
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx)
                    .reader
                    .read(cx)
                    .list_state()
                    .logical_scroll_top()
                    .item_ix,
                0
            )
        });
    }
    #[gpui_kit::test]
    fn open_command_loads_path_with_spaces_and_protects_unsaved_edits(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("another note.md");
        std::fs::write(&path, "# Opened document").unwrap();
        let (view, mut cx) = setup(cx, false);
        cx.simulate_keystrokes(":");
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                app.prompt.update(cx, |state, cx| {
                    state.set_value(format!("e {}", path.display()), window, cx)
                });
            })
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.doc.text, "# Opened document");
            assert_eq!(app.doc.path, Some(std::fs::canonicalize(&path).unwrap()));
            assert!(app.mode == Mode::Read);
        });
        std::fs::write(&path, "# Updated document").unwrap();
        cx.simulate_keystrokes(":");
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                app.prompt.update(cx, |state, cx| {
                    state.set_value("e another note.md", window, cx)
                });
            })
        });
        cx.simulate_keystrokes("enter");
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.doc.text, "# Updated document");
            assert_eq!(app.doc.path, Some(std::fs::canonicalize(&path).unwrap()));
            assert_eq!(cx.global::<crate::session::Session>().windows.len(), 1);
        });
        cx.simulate_keystrokes("i x escape");
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                app.open_document(path.to_str().unwrap(), window, cx)
            })
        });
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert!(app.doc.text.contains('x'));
            assert!(app.notice.as_deref().unwrap().contains("Unsaved changes"));
        });
    }

    #[cfg(unix)]
    #[gpui_kit::test]
    fn replace_command_activates_existing_dirty_window_through_alias(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("original.md");
        let alias = dir.path().join("alias.md");
        std::fs::write(&path, "Original").unwrap();
        std::os::unix::fs::symlink(&path, &alias).unwrap();

        let (requester, mut request_cx) = setup(cx, false);
        let (owner, entry) = request_cx.update(|_, cx| {
            let owner = crate::session::open(
                Document::open(&path).unwrap(),
                crate::session::gui_options(cx),
                cx,
            )
            .unwrap();
            let entry = cx.global::<crate::session::Session>().windows[1].clone();
            (owner, entry)
        });
        let mut owner_cx = VisualTestContext::from_window(entry.handle, &request_cx.cx);
        owner_cx.simulate_keystrokes("i ctrl-e x escape");

        for target in [&alias, &path] {
            request_cx.update(|window, cx| {
                window.activate_window();
                assert_eq!(cx.active_window(), Some(window.window_handle()));
            });
            request_cx.simulate_keystrokes(":");
            request_cx.update(|window, cx| {
                requester.update(cx, |app, cx| {
                    app.prompt.update(cx, |state, cx| {
                        state.set_value(format!("e {}", target.display()), window, cx)
                    });
                })
            });
            request_cx.simulate_keystrokes("enter");
            request_cx.run_until_parked();
            request_cx.update(|_, cx| {
                assert_eq!(cx.active_window(), Some(entry.handle));
                assert_eq!(cx.global::<crate::session::Session>().windows.len(), 2);
                assert!(requester.read(cx).doc.path.is_none());
                assert_eq!(requester.read(cx).doc.text, "# Hello\n\nA quiet world.\n");
                assert_eq!(owner.read(cx).doc.text, "Originalx");
                assert!(owner.read(cx).modified);
            });
        }
        assert_eq!(std::fs::read_to_string(path).unwrap(), "Original");
    }

    #[gpui_kit::test]
    fn save_as_rejects_missing_path_owned_by_another_window(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing.md");
        let (source, mut source_cx) = setup(cx, false);
        let owner = source_cx.update(|_, cx| {
            crate::session::open(
                Document::open(&path).unwrap(),
                crate::session::gui_options(cx),
                cx,
            )
            .unwrap()
        });

        source_cx.simulate_keystrokes("i ctrl-e x escape cmd-shift-s");
        assert!(source_cx.cx.did_prompt_for_new_path());
        source_cx
            .cx
            .simulate_new_path_selection(|_| Some(path.clone()));
        source_cx.run_until_parked();

        source_cx.update(|_, cx| {
            let source = source.read(cx);
            assert!(source.doc.path.is_none());
            assert!(source.modified);
            assert_eq!(source.doc.text, "# Hellox\n\nA quiet world.\n");
            assert!(source.notice.as_deref().unwrap().contains("already open"));
            assert_eq!(
                owner.read(cx).doc.path,
                Some(Document::canonical_path(&path).unwrap())
            );
        });
        assert!(!path.exists());
    }

    fn settle_frames(cx: &mut VisualTestContext) {
        use gpui_kit::test::TestWindowExt;
        for _ in 0..4 {
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.render_frame(cx);
            });
        }
    }

    #[gpui_kit::test]
    fn wheel_scrolls_document_from_gutters_and_chrome_without_double_scrolling(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::{ListOffset, ScrollDelta, ScrollEvent, point, px};
        let (view, mut cx) = setup(cx, false);
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                app.doc = Document::scratch(
                    (0..100)
                        .map(|i| format!("## Section {i}\n\nA paragraph with some words.\n\n"))
                        .collect(),
                    "Long report".into(),
                );
                app.refresh_document(window, cx);
            })
        });
        for keys in ["", "m", "escape i"] {
            if !keys.is_empty() {
                cx.simulate_keystrokes(keys);
            }
            settle_frames(&mut cx);
            let (bounds, size, editing, caret) = cx.update(|window, cx| {
                let app = view.read(cx);
                let editing = app.mode == Mode::Edit;
                let bounds = if editing {
                    app.editor
                        .as_ref()
                        .unwrap()
                        .read(cx)
                        .query(rich_view::ViewportBounds)
                        .unwrap()
                } else {
                    app.reader.read(cx).bounds()
                };
                let caret = app
                    .editor
                    .as_ref()
                    .map(|editor| source::cursor_position(editor.read(cx)));
                (bounds, window.viewport_size(), editing, caret)
            });
            let positions = [
                bounds.center(),
                point(px(8.), bounds.center().y),
                point(size.width - px(8.), bounds.center().y),
                point(size.width / 2., px(20.)),
                point(size.width / 2., size.height - px(12.)),
            ];
            let mut expected = None;
            for position in positions {
                cx.update(|_, cx| {
                    view.update(cx, |app, cx| {
                        if editing {
                            app.editor.as_ref().unwrap().update(cx, |editor, cx| {
                                editor.dispatch_command(
                                    ::gpui_rich::model::command::RichCommand::ScrollBy {
                                        delta_x: 0.,
                                        delta_y: 100_000.,
                                    },
                                    cx,
                                );
                            });
                        } else {
                            app.reader
                                .read(cx)
                                .list_state()
                                .scroll_to(ListOffset::default());
                        }
                        cx.notify();
                    })
                });
                settle_frames(&mut cx);
                cx.simulate_event(ScrollEvent {
                    position,
                    delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
                    ..Default::default()
                });
                settle_frames(&mut cx);
                let actual = cx.update(|_, cx| {
                    let app = view.read(cx);
                    if editing {
                        let editor = app.editor.as_ref().unwrap().read(cx);
                        assert_eq!(
                            Some(source::cursor_position(editor)),
                            caret,
                            "wheel must not move the caret"
                        );
                        (0, px(editor.query(rich_view::ViewState).scroll_y))
                    } else {
                        let top = app.reader.read(cx).list_state().logical_scroll_top();
                        (top.item_ix, top.offset_in_item)
                    }
                });
                assert_ne!(
                    actual,
                    (0, px(0.)),
                    "no scroll at {position:?}, mode {keys}"
                );
                assert_eq!(
                    *expected.get_or_insert(actual),
                    actual,
                    "scroll speed at {position:?}, mode {keys}"
                );
                if editing {
                    assert_eq!(actual.1, px(120.));
                }
            }
            if keys == "m" {
                let panel = cx.update(|window, _| {
                    use gpui_kit::test::TestWindowExt;
                    window.find("comments-panel").bounds()
                });
                let before = cx.update(|_, cx| {
                    view.read(cx)
                        .reader
                        .read(cx)
                        .list_state()
                        .logical_scroll_top()
                });
                cx.simulate_event(ScrollEvent {
                    position: panel.center(),
                    delta: ScrollDelta::Pixels(point(px(0.), px(-120.))),
                    ..Default::default()
                });
                settle_frames(&mut cx);
                let after = cx.update(|_, cx| {
                    view.read(cx)
                        .reader
                        .read(cx)
                        .list_state()
                        .logical_scroll_top()
                });
                assert_eq!(before, after, "comments must not scroll the document");
            }
        }
    }

    #[gpui_kit::test]
    fn local_and_embedded_images_render_and_keep_their_markdown_in_source(cx: &mut TestAppContext) {
        use gpui_kit::{ImageSource, ImgResourceLoader, Resource};
        let dir = tempfile::tempdir().unwrap();
        let assets = dir.path().join("images");
        std::fs::create_dir(&assets).unwrap();
        let png_url = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==";
        let png = assets.join("a picture.png");
        std::fs::write(
            &png,
            data_url::DataUrl::process(png_url)
                .unwrap()
                .decode_to_vec()
                .unwrap()
                .0,
        )
        .unwrap();
        let svg = assets.join("diagram.svg");
        std::fs::write(&svg, r##"<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="240"><rect width="1200" height="240" fill="#526b46"/></svg>"##).unwrap();
        let path = dir.path().join("README.md");
        let markdown = format!(
            "# Images\n\n![PNG](images/a%20picture.png)\n\n![SVG](images/diagram.svg)\n\n![Embedded]({png_url})\n"
        );
        std::fs::write(&path, &markdown).unwrap();
        let (view, mut cx) = setup(cx, false);
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                app.doc = Document::open(&path).unwrap();
                app.refresh_document(window, cx);
            })
        });
        settle_frames(&mut cx);
        cx.update(|window, cx| {
            for path in [&png, &svg] {
                let resource = Resource::Path(std::fs::canonicalize(path).unwrap().into());
                assert!(
                    ImageSource::Resource(resource.clone()).is_asset_cached(cx),
                    "reader requested {path:?}"
                );
                let result = window
                    .get_asset::<ImgResourceLoader>(&resource, cx)
                    .expect("image finished loading");
                assert!(result.is_ok(), "image decoded: {result:?}");
            }
            let embedded = view.read(cx).images.resolve(dir.path(), &png_url.into());
            assert!(
                embedded.is_asset_cached(cx),
                "embedded image decoded locally"
            );
        });
        cx.simulate_keystrokes("m escape i");
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            assert_eq!(
                source::text(view.read(cx).editor.as_ref().unwrap().read(cx)),
                markdown
            )
        });
        cx.simulate_keystrokes("escape");
        cx.update(|_, cx| assert_eq!(view.read(cx).doc.text, markdown));
    }

    #[gpui_kit::test]
    fn mermaid_preserves_source_across_modes_and_edits(cx: &mut TestAppContext) {
        let source = "# Diagram\n\n```mermaid\nflowchart LR\n A[Read] --> B[Edit]\n```\n\nAfter the diagram.\n";
        let (view, mut cx) = setup(cx, false);
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                app.doc = Document::scratch(source.into(), "Diagram".into());
                app.refresh_document(window, cx);
            })
        });
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.reader.read(cx).rendered_text().source(), source);
        });
        cx.simulate_keystrokes("i");
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx)
                    .editor
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .source_buffer()
                    .unwrap()
                    .text(),
                source
            );
        });
        let edited = source.replace("B[Edit]", "B[Comment]");
        cx.update(|_, cx| {
            view.update(cx, |app, cx| {
                app.editor.as_ref().unwrap().update(cx, |state, cx| {
                    state.set_source_buffer(SourceBuffer::new(edited.clone()), cx)
                });
            })
        });
        cx.simulate_keystrokes("escape");
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.doc.text, edited);
            assert_eq!(app.reader.read(cx).rendered_text().source(), edited);
        });
        cx.simulate_keystrokes("m escape");
        settle_frames(&mut cx);
        cx.update(|_, cx| assert_eq!(view.read(cx).doc.text, edited));
    }

    #[gpui_kit::test]
    fn clicking_a_diagram_comments_on_its_source_without_changing_it(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;
        let source = "```mermaid\nflowchart LR\n A --> B\n```\n";
        let (view, mut cx) = setup(cx, false);
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                app.doc = Document::scratch(source.into(), "Diagram".into());
                app.refresh_document(window, cx);
            })
        });
        settle_frames(&mut cx);
        cx.update(|window, cx| window.click(("mermaid", 0usize), cx));
        cx.update(|_, cx| assert!(view.read(cx).comment_draft.is_none()));
        cx.simulate_keystrokes("m");
        settle_frames(&mut cx);
        cx.update(|window, cx| window.click(("mermaid", 0usize), cx));
        settle_frames(&mut cx);
        cx.update(|window, cx| {
            let app = view.read(cx);
            assert_eq!(app.comment_draft.as_ref().unwrap().quote, source.trim_end());
            app.comment_input.clone().update(cx, |input, cx| {
                input.set_value("Clarify this link", window, cx)
            });
        });
        cx.simulate_keystrokes("cmd-enter");
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(app.comments.entries.len(), 1);
            assert_eq!(
                app.comments.entries[0].anchor.resolve(&app.doc.text),
                Some(0..source.trim_end().len())
            );
            assert_eq!(app.doc.text, source);
        });
        cx.update(|_, cx| view.update(cx, |app, _| app.readonly = true));
        cx.update(|window, cx| window.click(("mermaid", 0usize), cx));
        cx.update(|_, cx| assert!(view.read(cx).comment_draft.is_none()));
    }

    #[gpui_kit::test]
    fn source_caret_follows_reader_and_reader_follows_source_scroll(cx: &mut TestAppContext) {
        let (view, mut cx) = setup(cx, false);
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                app.doc = Document::scratch(
                    (0..100)
                        .map(|i| format!("## Section {i}\n\nParagraph {i}.\n\n"))
                        .collect(),
                    "Positions".into(),
                );
                app.refresh_document(window, cx);
            })
        });
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            view.update(cx, |app, cx| {
                app.reader
                    .read(cx)
                    .list_state()
                    .scroll_to(gpui_kit::ListOffset {
                        item_ix: 40,
                        offset_in_item: gpui_kit::px(0.),
                    });
                cx.notify();
            })
        });
        settle_frames(&mut cx);
        cx.simulate_keystrokes("i");
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            let app = view.read(cx);
            let editor = app.editor.as_ref().unwrap().read(cx);
            assert_eq!(
                source::cursor_position(editor).0,
                80,
                "section 20 starts on source line 81"
            );
            let caret = editor.query(rich_view::CaretBounds).unwrap();
            let viewport = editor.query(rich_view::ViewportBounds).unwrap();
            let block = editor.document().blocks()[80].id();
            let bounds = editor.query(rich_view::BlockBounds(block)).unwrap();
            assert!(
                (f32::from(bounds.size.height) - 19. * 1.22 * 1.35).abs() < 1.,
                "heading bounds: {bounds:?}"
            );
            assert!(f32::from(caret.size.height) > 0.);
            assert!((f32::from(viewport.size.width) - 680.).abs() < 1.);
            assert!(
                app.editor_source_offset(cx)
                    .abs_diff(app.doc.text.find("## Section 20\n").unwrap())
                    < 3
            );
        });
        // Scroll independently of the caret, then return to the reader.
        cx.update(|_, cx| {
            let editor = view.read(cx).editor.as_ref().unwrap().clone();
            editor.update(cx, |editor, cx| {
                // Each section has one heading row and three body rows.
                let section_height = 19. * 1.22 * 1.35 + 3. * 19. * 1.6;
                let scroll = editor.query(rich_view::ViewState).scroll_y;
                editor.dispatch_command(
                    ::gpui_rich::model::command::RichCommand::ScrollBy {
                        delta_x: 0.,
                        delta_y: scroll - 30. * section_height,
                    },
                    cx,
                );
            });
        });
        settle_frames(&mut cx);
        let scrolled_line = cx.update(|_, cx| {
            let ed = view.read(cx).editor.as_ref().unwrap().read(cx);
            assert_eq!(
                source::cursor_position(ed).0,
                80,
                "scrolling must not move the caret"
            );
            ed.source_buffer()
                .unwrap()
                .line_position(source::top_offset(ed))
                .unwrap()
                .0
        });
        assert!(scrolled_line > 80);
        let expected_block = scrolled_line.div_ceil(2);
        cx.simulate_keystrokes("escape");
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx)
                    .reader
                    .read(cx)
                    .list_state()
                    .logical_scroll_top()
                    .item_ix,
                expected_block
            )
        });
        cx.simulate_keystrokes("i");
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            assert_eq!(
                view.read(cx)
                    .editor
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .source_buffer()
                    .unwrap()
                    .line_position(source::cursor(
                        view.read(cx).editor.as_ref().unwrap().read(cx)
                    ))
                    .unwrap()
                    .0,
                expected_block * 2
            )
        });
    }

    #[gpui_kit::test]
    fn styled_source_updates_while_typing_and_preserves_paste_selection_and_history(
        cx: &mut TestAppContext,
    ) {
        use ::gpui_rich::model::{source::SourceEdit, style::StyleId};
        let original = "Héllo 世界\r\n\r\n**bold** and `code`\r\n";
        let (view, mut cx) = setup(cx, false);
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                app.doc = Document::scratch(original.into(), "Styled source".into());
                app.refresh_document(window, cx);
            })
        });
        cx.simulate_keystrokes("i");
        settle_frames(&mut cx);
        cx.update(|_, cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("# ".into())));
        cx.simulate_keystrokes("cmd-v");
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            let editor = view.read(cx).editor.as_ref().unwrap().read(cx);
            assert_eq!(source::text(editor), format!("# {original}"));
            assert_eq!(
                editor.document().blocks()[0].style().named_style,
                Some(StyleId(101))
            );
            assert_eq!(source::cursor(editor), 2);
        });
        cx.simulate_keystrokes("cmd-z");
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            let editor = view.read(cx).editor.as_ref().unwrap().read(cx);
            assert_eq!(source::text(editor), original);
            assert_eq!(
                editor.document().blocks()[0].style().named_style,
                Some(StyleId::NORMAL)
            );
        });
        cx.simulate_keystrokes("cmd-shift-z");
        let selection = 2..2 + "Héllo 世界".len();
        cx.update(|_, cx| {
            view.read(cx)
                .editor
                .as_ref()
                .unwrap()
                .clone()
                .update(cx, |editor, cx| {
                    editor.select_source(selection.end, selection.start, cx);
                });
        });
        cx.simulate_keystrokes("cmd-c cmd-shift-t cmd-+");
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                "Héllo 世界"
            );
            let editor = view.read(cx).editor.as_ref().unwrap().read(cx);
            assert_eq!(editor.source_selection(), Some(selection.clone()));
            assert_eq!(
                source::cursor(editor),
                selection.start,
                "selection direction survives restyling"
            );
            assert_eq!(source::text(editor), format!("# {original}"));
        });
        // Unicode replacement is one undoable source transaction; CRLF stays untouched.
        cx.update(|_, cx| {
            view.read(cx)
                .editor
                .as_ref()
                .unwrap()
                .clone()
                .update(cx, |editor, cx| {
                    let revision = editor.source_buffer().unwrap().revision();
                    editor
                        .apply_source_edits(
                            revision,
                            vec![SourceEdit {
                                range: selection,
                                text: "👋 café".into(),
                            }],
                            cx,
                        )
                        .unwrap();
                });
        });
        cx.simulate_keystrokes("escape i cmd-z escape");
        settle_frames(&mut cx);
        cx.update(|_, cx| assert_eq!(view.read(cx).doc.text, format!("# {original}")));
    }

    #[gpui_kit::test]
    fn source_kill_line_deletes_text_then_line_ending_and_undo_restores_both(
        cx: &mut TestAppContext,
    ) {
        let (view, mut cx) = setup(cx, false);
        cx.simulate_keystrokes("i ctrl-k");
        cx.update(|_, cx| {
            assert_eq!(
                source::text(view.read(cx).editor.as_ref().unwrap().read(cx)),
                "\n\nA quiet world.\n"
            )
        });
        cx.simulate_keystrokes("ctrl-k");
        cx.update(|_, cx| {
            assert_eq!(
                source::text(view.read(cx).editor.as_ref().unwrap().read(cx)),
                "\nA quiet world.\n"
            )
        });
        cx.simulate_keystrokes("cmd-z cmd-z escape");
        cx.update(|_, cx| assert_eq!(view.read(cx).doc.text, "# Hello\n\nA quiet world.\n"));
    }

    #[gpui_kit::test]
    fn edits_reparse_before_reader_anchor_is_restored(cx: &mut TestAppContext) {
        let (view, mut cx) = setup(cx, false);
        cx.update(|window, cx| view.update(cx, |app, cx| {
            app.doc = Document::scratch((0..200).map(|i| format!("## Section {i}\n\nSome text that is long enough to exercise background Markdown parsing.\n\n")).collect(), "Long".into());
            app.refresh_document(window, cx);
        }));
        settle_frames(&mut cx);
        cx.simulate_keystrokes("space space i");
        settle_frames(&mut cx);
        let line = cx.update(|_, cx| {
            view.read(cx)
                .editor
                .as_ref()
                .unwrap()
                .read(cx)
                .source_buffer()
                .unwrap()
                .line_position(source::cursor(
                    view.read(cx).editor.as_ref().unwrap().read(cx),
                ))
                .unwrap()
                .0
        });
        assert!(line > 0);
        cx.simulate_keystrokes("ctrl-e x escape");
        settle_frames(&mut cx);
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert!(app.pending_reader_anchor.is_none());
            assert_eq!(app.reader.read(cx).rendered_text().source(), app.doc.text);
            assert!(
                app.reader
                    .read(cx)
                    .list_state()
                    .logical_scroll_top()
                    .item_ix
                    > 0
            );
        });
    }
}
