// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

//! Offline, data-only Quick Look renderer. No GPUI, subprocesses, or filesystem access.
use regex::{Captures, Regex};
use std::{
    ffi::{CStr, CString, c_char},
    sync::LazyLock,
};
use syntect::{
    highlighting::ThemeSet,
    html::{ClassStyle, ClassedHTMLGenerator, css_for_theme_with_class_style},
    parsing::SyntaxSet,
    util::LinesWithEndings,
};

const MAX_BYTES: usize = 2 * 1024 * 1024;
static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_newlines);
static CODE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)<pre><code(?: class="language-([^"]*)")?>(.*?)</code></pre>"#).unwrap()
});
static IMAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<img src="([^"]*)" alt="([^"]*)"(?: title="[^"]*")? />"#).unwrap()
});
static SYNTAX_CSS: LazyLock<String> = LazyLock::new(|| {
    let themes = ThemeSet::load_defaults();
    let light =
        css_for_theme_with_class_style(&themes.themes["InspiredGitHub"], ClassStyle::Spaced)
            .unwrap_or_default();
    let dark =
        css_for_theme_with_class_style(&themes.themes["base16-ocean.dark"], ClassStyle::Spaced)
            .unwrap_or_default();
    format!("{light}\n@media(prefers-color-scheme:dark){{{dark}}}")
});

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\0', "\u{fffd}")
}

fn highlight(captures: &Captures<'_>) -> String {
    let plain = &captures[2];
    let language = captures.get(1).map_or("", |m| m.as_str());
    // A pathological code block should not monopolize Finder's preview process.
    if plain.len() > 128 * 1024 {
        return captures[0].into();
    }
    let language = match language {
        "ts" | "typescript" | "tsx" | "jsx" => "js",
        "bash" | "shell" => "sh",
        "yml" => "yaml",
        other => other,
    };
    let Some(syntax) = SYNTAXES
        .find_syntax_by_token(language)
        .or_else(|| SYNTAXES.find_syntax_by_extension(language))
    else {
        return captures[0].into();
    };
    // The Markdown compiler emits these entities in code. Decode once, then let
    // Syntect escape the text again while adding token spans.
    let code = plain
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&");
    let mut generator =
        ClassedHTMLGenerator::new_with_class_style(syntax, &SYNTAXES, ClassStyle::Spaced);
    for line in LinesWithEndings::from(&code) {
        if generator
            .parse_html_for_line_which_includes_newline(line)
            .is_err()
        {
            return captures[0].into();
        }
    }
    format!(
        "<pre><code class=\"code\">{}</code></pre>",
        generator.finalize()
    )
}

pub fn render(source: &str, title: &str) -> Result<String, &'static str> {
    if source.len() > MAX_BYTES {
        return Err("Markdown preview is limited to 2 MiB");
    }
    let mut options = markdown::Options::gfm();
    // Image URLs are filtered below. Links keep Markdown's safe-protocol rules,
    // and raw HTML stays disabled.
    options.compile.allow_any_img_src = true;
    let body = markdown::to_html_with_options(source.trim_start_matches('\u{feff}'), &options)
        .map_err(|_| "Could not parse Markdown")?;
    let body = IMAGE.replace_all(&body, |c: &Captures<'_>| {
        let uri = c[1].to_ascii_lowercase();
        if ["data:image/png;", "data:image/jpeg;", "data:image/gif;", "data:image/webp;", "data:image/svg+xml;"].iter().any(|prefix| uri.starts_with(prefix)) {
            return c[0].to_owned();
        }
        let alt = if c[2].is_empty() { "Image" } else { &c[2] };
        format!("<span class=\"image-placeholder\">{alt}<small>Open in Ditka to view this image</small></span>")
    });
    let body = CODE.replace_all(&body, highlight);
    Ok(format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="color-scheme" content="light dark"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'"><title>{}</title><style>{}
{}</style></head><body><main>{body}</main></body></html>"#,
        escape(title),
        *SYNTAX_CSS,
        include_str!("../../preview.css")
    ))
}

/// Returns owned UTF-8 HTML, or null for invalid/oversized input. The caller frees
/// the result with `ditka_quicklook_free`. Panics never cross the C boundary.
///
/// # Safety
/// `bytes` must point to `len` readable bytes and `title` to a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ditka_quicklook_render(
    bytes: *const u8,
    len: usize,
    title: *const c_char,
) -> *mut c_char {
    if bytes.is_null() || title.is_null() || len > MAX_BYTES {
        return std::ptr::null_mut();
    }
    std::panic::catch_unwind(|| {
        let input = unsafe { std::slice::from_raw_parts(bytes, len) };
        let source = std::str::from_utf8(input).ok()?;
        let title = unsafe { CStr::from_ptr(title) }.to_string_lossy();
        CString::new(render(source, &title).ok()?)
            .ok()
            .map(CString::into_raw)
    })
    .ok()
    .flatten()
    .unwrap_or(std::ptr::null_mut())
}

/// # Safety
/// `html` must be null or a live pointer returned by `ditka_quicklook_render`,
/// and must be freed exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ditka_quicklook_free(html: *mut c_char) {
    if !html.is_null() {
        drop(unsafe { CString::from_raw(html) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_gfm_and_highlights_code_in_both_appearances() {
        let html = render("# Héllo\n\n**bold** and *italic*\n\n- [x] Done\n\n| A | B |\n| - | - |\n| 1 | 2 |\n\n```rust\nfn main() { println!(\"hi\"); }\n```", "Notes").unwrap();
        for expected in [
            "<h1>Héllo</h1>",
            "<strong>bold</strong>",
            "<em>italic</em>",
            "<table>",
            "checkbox",
            "<span class=",
            "prefers-color-scheme:dark",
        ] {
            assert!(html.contains(expected), "missing {expected}");
        }
    }

    #[test]
    fn preview_has_no_active_html_or_external_images() {
        let html = render("<script>alert(1)</script>\n\n[bad](javascript:alert%281%29)\n\n![local](private.png)\n\n![remote](https://example.com/track.png)\n\n```html\n<script>alert(2)</script>\n```", "<script>title</script>").unwrap();
        assert!(!html.contains("<script>"));
        assert!(!html.contains("src=\"https://"));
        assert!(!html.contains("src=\"private"));
        assert!(!html.contains("href=\"javascript:"));
        assert!(html.contains("Content-Security-Policy"));
        assert_eq!(html.matches("Open in Ditka to view this image").count(), 2);
    }

    #[test]
    fn embedded_images_and_unknown_fences_remain_visible() {
        let html = render(
            "![dot](data:image/png;base64,AA==)\n\n```mermaid\nA --> B\n```",
            "Image",
        )
        .unwrap();
        assert!(html.contains("src=\"data:image/png;base64,AA==\""));
        assert!(html.contains("A --&gt; B"));
    }

    #[test]
    fn ffi_handles_empty_unicode_invalid_and_oversized_input() {
        let title = CString::new("Preview").unwrap();
        for text in ["", "\u{feff}# café 👋", "a\0b"] {
            let ptr = unsafe { ditka_quicklook_render(text.as_ptr(), text.len(), title.as_ptr()) };
            assert!(!ptr.is_null());
            assert!(
                unsafe { CStr::from_ptr(ptr) }
                    .to_str()
                    .unwrap()
                    .contains("</html>")
            );
            unsafe { ditka_quicklook_free(ptr) };
        }
        assert!(unsafe { ditka_quicklook_render([255u8].as_ptr(), 1, title.as_ptr()) }.is_null());
        assert!(render(&"x".repeat(MAX_BYTES + 1), "Large").is_err());
        assert!(unsafe { ditka_quicklook_render(std::ptr::null(), 0, title.as_ptr()) }.is_null());
    }
}
