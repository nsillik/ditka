// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

use gpui_kit::{
    base::{
        ColorTokens, ScrollbarStyles, ScrollbarTheme, Theme, ThemeAppearance, text::TextViewStyle,
    },
    *,
};

#[derive(Clone, Copy)]
pub struct Palette {
    pub paper: Hsla,
    pub ink: Hsla,
    pub muted: Hsla,
    pub faint: Hsla,
    pub accent: Hsla,
    pub code: Hsla,
}
impl Palette {
    pub fn new(dark: bool) -> Self {
        let c = if dark {
            [0x1d201f, 0xdeddd5, 0x92988f, 0x363c37, 0xa8bc95, 0x272c28]
        } else {
            [0xfaf9f6, 0x2e322c, 0x818579, 0xe5e5dc, 0x526b46, 0xf0f0e9]
        };
        Self {
            paper: rgb(c[0]).into(),
            ink: rgb(c[1]).into(),
            muted: rgb(c[2]).into(),
            faint: rgb(c[3]).into(),
            accent: rgb(c[4]).into(),
            code: rgb(c[5]).into(),
        }
    }
    pub fn install(self, dark: bool, cx: &mut App) {
        let mut theme = Theme::default();
        theme.appearance = if dark {
            ThemeAppearance::Dark
        } else {
            ThemeAppearance::Light
        };
        theme.tokens.colors = if dark {
            ColorTokens::dark()
        } else {
            ColorTokens::light()
        };
        let c = &mut theme.tokens.colors;
        c.background = self.paper;
        c.surface = self.paper;
        c.foreground = self.ink;
        c.surface_foreground = self.ink;
        c.muted_foreground = self.muted;
        c.accent = self.code;
        c.primary = self.accent;
        c.border = self.faint;
        c.selection = self.accent.alpha(0.22);
        // Zero geometry in every state removes the thumb and its drag gutter.
        // Scrolling remains owned by the document/editor, not the scrollbar.
        theme.scrollbar = ScrollbarTheme::new().with_styles(
            ScrollbarStyles::default()
                .track(|s| {
                    s.width(px(0.))
                        .bg(transparent_black())
                        .border_color(transparent_black())
                })
                .track_hover(|s| {
                    s.width(px(0.))
                        .bg(transparent_black())
                        .border_color(transparent_black())
                })
                .track_active(|s| {
                    s.width(px(0.))
                        .bg(transparent_black())
                        .border_color(transparent_black())
                })
                .thumb(|s| s.width(px(0.)).inset(px(0.)).bg(transparent_black()))
                .thumb_hover(|s| s.width(px(0.)).inset(px(0.)).bg(transparent_black()))
                .thumb_active(|s| s.width(px(0.)).inset(px(0.)).bg(transparent_black())),
        );
        theme.tokens.typography.mono = "Menlo".into();
        cx.set_global(theme);
    }
    pub fn markdown(self, font_size: f32) -> TextViewStyle {
        TextViewStyle::default()
            .with_foreground(self.ink)
            .with_muted_foreground(self.muted)
            .with_border(self.faint)
            .with_link(self.accent)
            .with_selection(self.accent.alpha(0.22))
            .with_code_background(self.code)
            // Inline code has its own highlight colors; the code-block
            // background does not replace the renderer's light default.
            .with_inline_code(HighlightStyle {
                color: Some(self.ink),
                background_color: Some(self.code),
                ..Default::default()
            })
            .with_paragraph_gap(rems(0.95))
            .with_heading(move |level| {
                StyleRefinement::default()
                    .font_family(if level == 1 {
                        "Charter"
                    } else {
                        ".SystemUIFont"
                    })
                    .font_weight(if level == 1 {
                        FontWeight::NORMAL
                    } else {
                        FontWeight::SEMIBOLD
                    })
                    .text_size(px(font_size
                        * match level {
                            1 => 2.0,
                            2 => 1.22,
                            3 => 1.06,
                            _ => 1.0,
                        }))
                    .line_height(relative(1.35))
            })
            .with_code_block(
                StyleRefinement::default()
                    .font_family("Menlo")
                    .text_size(px(font_size * 0.70))
                    .line_height(relative(1.65))
                    .p(px(16.))
                    .rounded(px(5.)),
            )
            .with_inline_code_style(
                StyleRefinement::default()
                    .font_family("Menlo")
                    .text_size(px(font_size * 0.75)),
            )
    }
}
