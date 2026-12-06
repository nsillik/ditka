// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

//! Shared, bounded syntax cache for reading and editing code fences.
use gpui_kit::{FontStyle as GpuiFontStyle, FontWeight, HighlightStyle, rgba};
use std::{
    collections::VecDeque,
    ops::Range,
    sync::{Arc, LazyLock, Mutex},
};
use syntect::{
    easy::HighlightLines,
    highlighting::{FontStyle, ThemeSet},
    parsing::SyntaxSet,
    util::LinesWithEndings,
};

type Spans = Vec<(Range<usize>, HighlightStyle)>;
struct Entry {
    code: String,
    language: String,
    dark: bool,
    spans: Spans,
}
struct Highlighter {
    syntaxes: SyntaxSet,
    themes: ThemeSet,
    cache: VecDeque<Entry>,
    bytes: usize,
}
static HIGHLIGHTER: LazyLock<Mutex<Highlighter>> = LazyLock::new(|| {
    Mutex::new(Highlighter {
        syntaxes: SyntaxSet::load_defaults_newlines(),
        themes: ThemeSet::load_defaults(),
        cache: VecDeque::new(),
        bytes: 0,
    })
});

pub fn highlight(code: &str, language: &str, dark: bool) -> Spans {
    let mut h = HIGHLIGHTER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = h
        .cache
        .iter()
        .find(|e| e.dark == dark && e.language == language && e.code == code)
    {
        return entry.spans.clone();
    }
    let token = match language.trim().split_whitespace().next().unwrap_or("") {
        "typescript" | "ts" | "tsx" | "jsx" => "js",
        "shell" | "bash" | "console" => "sh",
        "yml" => "yaml",
        other => other,
    };
    let Some(syntax) = h
        .syntaxes
        .find_syntax_by_token(token)
        .or_else(|| h.syntaxes.find_syntax_by_extension(token))
    else {
        return vec![];
    };
    let theme = &h.themes.themes[if dark {
        "base16-ocean.dark"
    } else {
        "InspiredGitHub"
    }];
    let mut highlighter = HighlightLines::new(syntax, theme);
    let mut spans = Vec::new();
    let mut offset = 0;
    for line in LinesWithEndings::from(code) {
        let Ok(runs) = highlighter.highlight_line(line, &h.syntaxes) else {
            offset += line.len();
            continue;
        };
        for (style, text) in runs {
            let c = style.foreground;
            spans.push((
                offset..offset + text.len(),
                HighlightStyle {
                    color: Some(rgba(u32::from_be_bytes([c.r, c.g, c.b, c.a])).into()),
                    font_weight: style
                        .font_style
                        .contains(FontStyle::BOLD)
                        .then_some(FontWeight::BOLD),
                    font_style: style
                        .font_style
                        .contains(FontStyle::ITALIC)
                        .then_some(GpuiFontStyle::Italic),
                    ..Default::default()
                },
            ));
            offset += text.len();
        }
    }
    // Bound both retained source and token overhead; very large blocks still work uncached.
    let cost = code.len() + spans.len() * 128;
    if cost <= 4 * 1024 * 1024 {
        while h.bytes + cost > 4 * 1024 * 1024 || h.cache.len() >= 128 {
            let Some(old) = h.cache.pop_front() else {
                break;
            };
            h.bytes -= old.code.len() + old.spans.len() * 128;
        }
        h.bytes += cost;
        h.cache.push_back(Entry {
            code: code.into(),
            language: language.into(),
            dark,
            spans: spans.clone(),
        });
    }
    spans
}

type Callback = dyn Fn(&gpui_kit::base::text::CodeBlock) -> Spans + Send + Sync;
static LIGHT: LazyLock<Arc<Callback>> = LazyLock::new(|| {
    Arc::new(|block| highlight(&block.code(), block.lang().as_deref().unwrap_or(""), false))
});
static DARK: LazyLock<Arc<Callback>> = LazyLock::new(|| {
    Arc::new(|block| highlight(&block.code(), block.lang().as_deref().unwrap_or(""), true))
});
pub fn highlighter(dark: bool) -> Arc<Callback> {
    if dark { DARK.clone() } else { LIGHT.clone() }
}
