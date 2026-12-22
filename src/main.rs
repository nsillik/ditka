// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

mod app;
mod images;
#[cfg(target_os = "macos")]
mod macos;
mod mermaid;
mod session;
mod source;
mod syntax;
mod theme;

use anyhow::{Context, Result, ensure};
use clap::Parser;
use ditka::{cli::Cli, document::Document};
use gpui_kit::*;
use std::io::{IsTerminal, Read};

#[cfg(target_os = "macos")]
fn install_dock_icon() {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let main_thread = MainThreadMarker::new().expect("Ditka must start on the main thread");
    let data = NSData::with_bytes(include_bytes!("../assets/Ditka.icns"));
    let image = NSImage::initWithData(NSImage::alloc(), &data)
        .expect("the bundled Ditka icon must be readable");
    // The bundle icon serves Finder; AppKit owns the running Dock tile.
    unsafe { NSApplication::sharedApplication(main_thread).setApplicationIconImage(Some(&image)) };
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    #[cfg(target_os = "macos")]
    macos::use_bundle_executable()?;
    #[cfg(target_os = "macos")]
    let bundle_use = macos::update::register()?;
    // Keep the registration even if Sparkle fails to load in this process.
    #[cfg(target_os = "macos")]
    let updater_use = bundle_use.clone();
    ensure!(
        cli.files.iter().filter(|p| p.as_os_str() == "-").count() <= 1,
        "stdin (-) can only be opened once"
    );
    let implicit_stdin = cli.files.is_empty() && !std::io::stdin().is_terminal();
    let mut stdin_text = None;
    if implicit_stdin || cli.files.iter().any(|p| p.as_os_str() == "-") {
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .context("Cannot read UTF-8 Markdown from stdin")?;
        stdin_text = Some(text);
    }
    let mut documents = Vec::new();
    for path in &cli.files {
        documents.push(if path.as_os_str() == "-" {
            Document::scratch(
                stdin_text.take().unwrap_or_default(),
                "Standard input".into(),
            )
        } else {
            Document::open(path)?
        });
    }
    if documents.is_empty() {
        documents.push(match stdin_text.filter(|text| !text.is_empty()) {
            Some(text) => Document::scratch(text, "Standard input".into()),
            None => Document::scratch(
                include_str!("../assets/welcome.md").into(),
                "Welcome".into(),
            ),
        });
    }
    if let Some(title) = &cli.title {
        for doc in &mut documents {
            doc.title.clone_from(title);
        }
    }
    let (open_tx, open_rx) = async_channel::unbounded();
    #[cfg(target_os = "macos")]
    let native_quit = macos::install_quit_handler()?;
    let application = gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .with_quit_mode(if cfg!(target_os = "macos") {
            QuitMode::Explicit
        } else {
            QuitMode::LastWindowClosed
        });
    application.on_open_urls(move |urls| {
        let _ = open_tx.try_send(urls);
    });
    application.run(move |cx| {
        gpui_kit::init(cx);
        #[cfg(target_os = "macos")]
        install_dock_icon();
        app::bind_keys(cx);
        cx.set_global(session::Session {
            windows: vec![],
            options: cli.clone(),
            quitting: false,
        });
        cx.set_menus([
            Menu::new("Ditka").items([
                #[cfg(target_os = "macos")]
                MenuItem::action("Install Command-Line Tool…", app::InstallCommandLineTool),
                #[cfg(target_os = "macos")]
                MenuItem::separator(),
                MenuItem::action("Quit Ditka", app::Quit),
            ]),
            Menu::new("File").items([
                MenuItem::action("New Document", app::NewDocument),
                MenuItem::action("Open…", app::OpenDocuments),
                MenuItem::separator(),
                MenuItem::action("Save", app::Save),
                MenuItem::action("Save As…", app::SaveAs),
                MenuItem::separator(),
                MenuItem::action("Close Window", app::Close),
            ]),
            Menu::new("Window").items([MenuItem::action("Next Document", app::NextDocument)]),
        ]);
        #[cfg(target_os = "macos")]
        {
            macos::start_updater(cx, updater_use);
            cx.spawn(async move |cx| {
                while native_quit.recv().await.is_ok() {
                    cx.update(session::quit);
                }
            })
            .detach();
        }
        for doc in documents {
            if let Err(error) = session::open(doc, cli.clone(), cx) {
                eprintln!("ditka: cannot open window: {error:#}");
                std::process::exit(1);
            }
        }
        cx.spawn(async move |cx| {
            while let Ok(urls) = open_rx.recv().await {
                let paths = urls
                    .into_iter()
                    .filter_map(|value| {
                        url::Url::parse(&value)
                            .ok()
                            .and_then(|url| url.to_file_path().ok())
                            .or_else(|| {
                                let path = std::path::PathBuf::from(value);
                                path.is_absolute().then_some(path)
                            })
                    })
                    .collect();
                cx.update(|cx| session::open_paths(paths, cx));
            }
        })
        .detach();
    });
    Ok(())
}
