// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

//! Document windows share an application lifetime, not document state.
use crate::app::{Close, Ditka};
use ditka::{cli::Cli, document::Document};
use gpui_kit::*;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct DocumentWindow {
    pub handle: AnyWindowHandle,
    pub view: WeakEntity<Ditka>,
}

pub struct Session {
    pub windows: Vec<DocumentWindow>,
    pub options: Cli,
    pub quitting: bool,
}
impl Global for Session {}

pub fn register(window: &Window, view: WeakEntity<Ditka>, options: &Cli, cx: &mut App) {
    #[cfg(target_os = "macos")]
    crate::macos::document_opened();
    if !cx.has_global::<Session>() {
        cx.set_global(Session {
            windows: vec![],
            options: options.clone(),
            quitting: false,
        });
    }
    cx.update_global::<Session, _>(|session, _| {
        session.windows.push(DocumentWindow {
            handle: window.window_handle(),
            view,
        })
    });
}

pub fn window_for_path(
    canonical_path: &Path,
    exclude: Option<WindowId>,
    cx: &App,
) -> Option<(AnyWindowHandle, Entity<Ditka>)> {
    cx.try_global::<Session>()?
        .windows
        .iter()
        .filter(|entry| Some(entry.handle.window_id()) != exclude)
        .find_map(|entry| {
            let view = entry.view.upgrade()?;
            (view.read(cx).document_path() == Some(canonical_path)).then_some((entry.handle, view))
        })
}

pub fn check_save_as_destination(
    canonical_path: &Path,
    current: WindowId,
    cx: &App,
) -> anyhow::Result<()> {
    if window_for_path(canonical_path, Some(current), cx).is_some() {
        anyhow::bail!("That file is already open in another window. Choose a new name.");
    }
    Ok(())
}

pub fn activate_window(handle: AnyWindowHandle, cx: &mut App) -> anyhow::Result<()> {
    handle.update(cx, |_, window, cx| {
        window.activate_window();
        cx.activate(true);
    })
}

pub fn open(doc: Document, options: Cli, cx: &mut App) -> anyhow::Result<Entity<Ditka>> {
    // Canonical paths reuse the existing window, including any unsaved edits.
    if let Some(path) = &doc.path
        && let Some((handle, view)) = window_for_path(path, None, cx)
    {
        activate_window(handle, cx)?;
        return Ok(view);
    }
    let count = cx
        .try_global::<Session>()
        .map_or(0, |session| session.windows.len());
    let mut bounds = Bounds::centered(None, size(px(940.), px(820.)), cx);
    let cascade = px((count % 5) as f32 * 24.);
    bounds.origin += point(cascade, cascade);
    let options_window = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(doc.title.clone().into()),
            appears_transparent: true,
            ..Default::default()
        }),
        window_min_size: Some(size(px(420.), px(300.))),
        ..Default::default()
    };
    let (handle, view) = gpui_kit::open_window(options_window, cx, |window, cx| {
        cx.new(|cx| Ditka::new(doc, options, window, cx))
    })?;
    activate_window(handle, cx)?;
    Ok(view)
}

pub fn gui_options(cx: &App) -> Cli {
    let mut options = cx.global::<Session>().options.clone();
    options.files.clear();
    options.edit = false;
    options.line = None;
    options.title = None;
    options
}

pub fn open_paths(paths: Vec<PathBuf>, cx: &mut App) {
    for path in paths {
        let result = Document::open(&path).and_then(|doc| open(doc, gui_options(cx), cx));
        if let Err(error) = result {
            show_error(format!("Cannot open {}: {error}", path.display()), cx);
        }
    }
}

pub fn new_document(cx: &mut App) {
    let mut options = gui_options(cx);
    options.readonly = false;
    options.edit = true;
    if let Err(error) = open(
        Document::scratch(String::new(), "Untitled".into()),
        options,
        cx,
    ) {
        show_error(error.to_string(), cx);
    }
}

fn show_error(message: String, cx: &mut App) {
    eprintln!("ditka: {message}");
    if let Some(entry) = cx.global::<Session>().windows.last().cloned() {
        let _ = entry.handle.update(cx, |_, _, cx| {
            entry
                .view
                .update(cx, |view, cx| view.show_notice(message, cx))
        });
    }
}

pub fn next_window(current: WindowId, cx: &mut App) {
    let windows = &cx.global::<Session>().windows;
    if windows.len() < 2 {
        return;
    }
    let index = windows
        .iter()
        .position(|entry| entry.handle.window_id() == current)
        .unwrap_or(0);
    let handle = windows[(index + 1) % windows.len()].handle;
    let _ = handle.update(cx, |_, window, cx| {
        window.activate_window();
        cx.activate(true);
    });
}

pub fn finish_close(window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    cx.update_global::<Session, _>(|session, _| {
        session
            .windows
            .retain(|entry| entry.handle.window_id() != id)
    });
    window.remove_window();
    if cx.global::<Session>().quitting {
        cx.defer(continue_quit);
    } else {
        #[cfg(target_os = "macos")]
        if cx.global::<Session>().windows.is_empty() {
            crate::macos::quit_after_close(cx);
        }
    }
}

pub fn cancel_quit(cx: &mut App) {
    cx.update_global::<Session, _>(|session, _| session.quitting = false);
    #[cfg(target_os = "macos")]
    crate::macos::reply_to_quit(cx, false);
}

pub fn quit(cx: &mut App) {
    if cx.global::<Session>().quitting {
        return;
    }
    cx.update_global::<Session, _>(|session, _| session.quitting = true);
    cx.defer(continue_quit);
}

fn continue_quit(cx: &mut App) {
    if !cx.global::<Session>().quitting {
        return;
    }
    let entry = cx.global::<Session>().windows.last().cloned();
    if let Some(entry) = entry {
        let close = entry.handle.update(cx, |_, window, cx| {
            window.activate_window();
            entry
                .view
                .update(cx, |view, cx| view.close(&Close, window, cx))
        });
        if !matches!(close, Ok(Ok(()))) {
            cancel_quit(cx);
        }
    } else {
        cx.update_global::<Session, _>(|session, _| session.quitting = false);
        #[cfg(target_os = "macos")]
        crate::macos::quit_after_close(cx);
        #[cfg(not(target_os = "macos"))]
        cx.quit();
    }
}
