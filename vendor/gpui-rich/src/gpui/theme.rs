//! Visual theme tokens for [`crate::gpui::element::RichDocumentElement`] and built-in UI chrome,
//! organized by semantic domain with Light/Dark presets, typed extension theme storage,
//! and `gpui-kit` [`gpui_kit::base::Theme`] synchronization.

use crate::gpui::shaper::rgba_to_hsla;
use crate::model::block::TableBorderStyle;
use crate::model::inline::ChipKind;
use crate::model::style::RgbaColor;
use gpui_kit::{
    App, BoxShadow, Hsla, SharedString, base::Theme as GpuiBaseTheme, base::ThemeAppearance, point,
    px,
};
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

/// Color tokens for a single [`ChipKind`] smart chip pill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmartChipColors {
    pub background: Hsla,
    pub border: Hsla,
    pub text: Hsla,
}

/// Complete smart chip palette indexed by [`ChipKind`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmartChipPalette {
    pub person: SmartChipColors,
    pub date: SmartChipColors,
    pub document: SmartChipColors,
    pub tag: SmartChipColors,
}

impl SmartChipPalette {
    /// Default light-mode smart chip palette.
    pub fn light() -> Self {
        Self {
            person: SmartChipColors {
                background: rgba_to_hsla(RgbaColor::rgb(0xe8, 0xf0, 0xfe)),
                border: rgba_to_hsla(RgbaColor::rgb(0xae, 0xcb, 0xfa)),
                text: rgba_to_hsla(RgbaColor::rgb(0x17, 0x4e, 0xa6)),
            },
            date: SmartChipColors {
                background: rgba_to_hsla(RgbaColor::rgb(0xfe, 0xf3, 0xc7)),
                border: rgba_to_hsla(RgbaColor::rgb(0xfc, 0xd3, 0x4d)),
                text: rgba_to_hsla(RgbaColor::rgb(0x92, 0x40, 0x0e)),
            },
            document: SmartChipColors {
                background: rgba_to_hsla(RgbaColor::rgb(0xdc, 0xfc, 0xe7)),
                border: rgba_to_hsla(RgbaColor::rgb(0x86, 0xef, 0xac)),
                text: rgba_to_hsla(RgbaColor::rgb(0x16, 0x65, 0x34)),
            },
            tag: SmartChipColors {
                background: rgba_to_hsla(RgbaColor::rgb(0xf3, 0xe8, 0xff)),
                border: rgba_to_hsla(RgbaColor::rgb(0xd8, 0xb4, 0xfe)),
                text: rgba_to_hsla(RgbaColor::rgb(0x6b, 0x21, 0xa8)),
            },
        }
    }

    /// Default dark-mode smart chip palette.
    pub fn dark() -> Self {
        Self {
            person: SmartChipColors {
                background: rgba_to_hsla(RgbaColor::rgba(0x1f, 0x6f, 0xeb, 0x38)),
                border: rgba_to_hsla(RgbaColor::rgba(0x58, 0xa6, 0xff, 0x70)),
                text: rgba_to_hsla(RgbaColor::rgb(0xa5, 0xd6, 0xff)),
            },
            date: SmartChipColors {
                background: rgba_to_hsla(RgbaColor::rgba(0xd2, 0x99, 0x22, 0x38)),
                border: rgba_to_hsla(RgbaColor::rgba(0xe3, 0xb3, 0x41, 0x70)),
                text: rgba_to_hsla(RgbaColor::rgb(0xf8, 0xe3, 0xa1)),
            },
            document: SmartChipColors {
                background: rgba_to_hsla(RgbaColor::rgba(0x23, 0x86, 0x36, 0x38)),
                border: rgba_to_hsla(RgbaColor::rgba(0x3f, 0xb9, 0x50, 0x70)),
                text: rgba_to_hsla(RgbaColor::rgb(0x7e, 0xe7, 0x87)),
            },
            tag: SmartChipColors {
                background: rgba_to_hsla(RgbaColor::rgba(0x89, 0x57, 0xe5, 0x38)),
                border: rgba_to_hsla(RgbaColor::rgba(0xbc, 0x8c, 0xff, 0x70)),
                text: rgba_to_hsla(RgbaColor::rgb(0xd2, 0xa8, 0xff)),
            },
        }
    }

    /// Returns the chip color tokens for `kind`.
    pub fn for_kind(&self, kind: ChipKind) -> SmartChipColors {
        match kind {
            ChipKind::Person => self.person,
            ChipKind::Date => self.date,
            ChipKind::Document => self.document,
            ChipKind::Tag => self.tag,
        }
    }
}

/// Document canvas, typography, highlight, and caret tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct CanvasTheme {
    /// Backdrop behind the infinite-length paper sheet in `HorizontalLayout::Paper` mode.
    /// Setting alpha to `0.0` skips painting the backdrop fill.
    pub desk_background: Hsla,
    /// Primary document surface (paper sheet fill in `Paper` mode, full canvas in `Fill` mode).
    /// Setting alpha to `0.0` in `Fill` mode skips painting the canvas fill.
    pub surface_background: Hsla,
    /// Primary body and heading text color (remaps semantic black text across light/dark themes).
    pub text: Hsla,
    /// Inverse text color (white in light themes, dark in dark themes).
    pub inverse_text: Hsla,
    /// Muted foreground color for subtitles, list markers, chevrons, code tags, and placeholders.
    pub muted_text: Hsla,
    /// Hyperlink and footnote reference color (remaps semantic [`RgbaColor::LINK`]).
    pub link: Hsla,
    /// Primary accent color for active guides, links, and focus indicators.
    pub accent: Hsla,
    /// Contrasting foreground painted on top of [`Self::accent`].
    pub accent_foreground: Hsla,
    /// Translucent text selection highlight painted on Layer 2.
    pub selection_background: Hsla,
    /// Highlight fill for inactive find-in-document search matches.
    pub search_match_background: Hsla,
    /// Highlight fill for the active find-in-document search match.
    pub search_active_match_background: Hsla,
    /// Maximum alpha applied to inline text highlight backgrounds so selection and text stay legible.
    pub highlight_max_opacity: f32,
    /// Caret indicator fill color painted on Layer 5.
    pub caret_color: Hsla,
    /// Caret width in pixels.
    pub caret_width: f32,
    /// Caret corner radius in pixels.
    pub caret_radius: f32,
}

impl CanvasTheme {
    /// Default light canvas tokens.
    pub fn light() -> Self {
        Self {
            desk_background: rgba_to_hsla(RgbaColor::rgb(0xee, 0xf2, 0xf6)),
            surface_background: rgba_to_hsla(RgbaColor::WHITE),
            text: rgba_to_hsla(RgbaColor::BLACK),
            inverse_text: rgba_to_hsla(RgbaColor::WHITE),
            muted_text: rgba_to_hsla(RgbaColor::MUTED),
            link: rgba_to_hsla(RgbaColor::LINK),
            accent: rgba_to_hsla(RgbaColor::LINK),
            accent_foreground: rgba_to_hsla(RgbaColor::WHITE),
            selection_background: rgba_to_hsla(RgbaColor::rgba(0x0b, 0x57, 0xd0, 0x38)),
            search_match_background: rgba_to_hsla(RgbaColor::rgba(0xff, 0xee, 0xa0, 0xa8)),
            search_active_match_background: rgba_to_hsla(RgbaColor::rgba(0xff, 0xc8, 0x3d, 0xd8)),
            highlight_max_opacity: 0.42,
            caret_color: rgba_to_hsla(RgbaColor::LINK),
            caret_width: 2.0,
            caret_radius: 0.0,
        }
    }

    /// Default dark canvas tokens.
    pub fn dark() -> Self {
        Self {
            desk_background: rgba_to_hsla(RgbaColor::rgb(0x0d, 0x11, 0x17)),
            surface_background: rgba_to_hsla(RgbaColor::rgb(0x16, 0x1b, 0x22)),
            text: rgba_to_hsla(RgbaColor::rgb(0xe6, 0xed, 0xf3)),
            inverse_text: rgba_to_hsla(RgbaColor::rgb(0x16, 0x1b, 0x22)),
            muted_text: rgba_to_hsla(RgbaColor::rgb(0x8b, 0x94, 0x9e)),
            link: rgba_to_hsla(RgbaColor::rgb(0x58, 0xa6, 0xff)),
            accent: rgba_to_hsla(RgbaColor::rgb(0x58, 0xa6, 0xff)),
            accent_foreground: rgba_to_hsla(RgbaColor::rgb(0x0d, 0x11, 0x17)),
            selection_background: rgba_to_hsla(RgbaColor::rgba(0x38, 0x8b, 0xfd, 0x48)),
            search_match_background: rgba_to_hsla(RgbaColor::rgba(0xd2, 0x99, 0x22, 0x5c)),
            search_active_match_background: rgba_to_hsla(RgbaColor::rgba(0xf0, 0xb4, 0x29, 0x99)),
            highlight_max_opacity: 0.32,
            caret_color: rgba_to_hsla(RgbaColor::rgb(0x58, 0xa6, 0xff)),
            caret_width: 2.0,
            caret_radius: 0.0,
        }
    }
}

/// Visual tokens exclusively controlling the continuous paper sheet chrome in `Paper` layout mode.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PaperTheme {
    /// Border stroke around the continuous paper sheet.
    pub border: Hsla,
    /// Border stroke width in pixels.
    pub border_width: f32,
    /// Corner radius of the continuous paper sheet in pixels.
    pub radius: f32,
    /// Drop shadows painted beneath the continuous paper sheet.
    pub shadow: Vec<BoxShadow>,
}

impl PaperTheme {
    /// Default light paper sheet chrome.
    pub fn light() -> Self {
        Self {
            border: rgba_to_hsla(RgbaColor::rgb(0xd8, 0xde, 0xe4)),
            border_width: 1.0,
            radius: 3.0,
            shadow: vec![BoxShadow {
                color: rgba_to_hsla(RgbaColor::rgba(0x1f, 0x23, 0x28, 0x1c)),
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(10.0),
                spread_radius: px(0.0),
                inset: false,
            }],
        }
    }

    /// Default dark paper sheet chrome.
    pub fn dark() -> Self {
        Self {
            border: rgba_to_hsla(RgbaColor::rgb(0x30, 0x36, 0x3d)),
            border_width: 1.0,
            radius: 3.0,
            shadow: vec![BoxShadow {
                color: rgba_to_hsla(RgbaColor::rgba(0x00, 0x00, 0x00, 0x66)),
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(10.0),
                spread_radius: px(0.0),
                inset: false,
            }],
        }
    }
}

/// Visual tokens exclusively controlling built-in document blocks and inline content.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct BlockTheme {
    /// Vertical accent rail painted for blockquotes.
    pub blockquote_rail: Hsla,
    /// Corner radius for blockquote accent rails in pixels.
    pub blockquote_rail_radius: f32,
    /// Code block frame fill color.
    pub code_background: Hsla,
    /// Code block frame border color.
    pub code_border: Hsla,
    /// Code block frame corner radius in points (scaled by zoom).
    pub code_radius: f32,
    /// Inline code pill background color.
    pub inline_code_background: Hsla,
    /// Inline code pill corner radius in points (scaled by zoom).
    pub inline_code_radius: f32,
    /// Table header cell default background fill.
    pub table_header_background: Hsla,
    /// Table body cell default background fill.
    pub table_cell_background: Hsla,
    /// Default table border color when a table uses [`TableBorderStyle::default`].
    pub table_border: Hsla,
    /// Horizontal rule stroke color.
    pub rule_color: Hsla,
    /// Horizontal rule stroke thickness in pixels.
    pub rule_thickness: f32,
    /// Inline image placeholder background fill.
    pub image_placeholder_background: Hsla,
    /// Inline image placeholder border color.
    pub image_placeholder_border: Hsla,
    /// Inline image corner radius in points (scaled by zoom).
    pub image_radius: f32,
    /// Unchecked checklist box background fill.
    pub checkbox_unchecked_background: Hsla,
    /// Unchecked checklist box border color.
    pub checkbox_unchecked_border: Hsla,
    /// Checked checklist box fill and border color.
    pub checkbox_checked_background: Hsla,
    /// Contrasting indicator painted inside checked checklist boxes.
    pub checkbox_checked_foreground: Hsla,
    /// Checklist box corner radius in points (scaled by zoom).
    pub checkbox_radius: f32,
    /// Smart chip color palettes.
    pub smart_chips: SmartChipPalette,
}

impl BlockTheme {
    /// Default light document block and inline tokens.
    pub fn light() -> Self {
        Self {
            blockquote_rail: rgba_to_hsla(RgbaColor::rgb(0xd0, 0xd7, 0xde)),
            blockquote_rail_radius: 1.5,
            code_background: rgba_to_hsla(RgbaColor::rgb(0xf6, 0xf8, 0xfa)),
            code_border: rgba_to_hsla(RgbaColor::rgb(0xd0, 0xd7, 0xde)),
            code_radius: 5.0,
            inline_code_background: rgba_to_hsla(RgbaColor::INLINE_CODE_BG),
            inline_code_radius: 3.0,
            table_header_background: rgba_to_hsla(RgbaColor::rgb(0xf6, 0xf8, 0xfa)),
            table_cell_background: rgba_to_hsla(RgbaColor::WHITE),
            table_border: rgba_to_hsla(TableBorderStyle::default().color),
            rule_color: rgba_to_hsla(RgbaColor::rgb(0xd8, 0xde, 0xe4)),
            rule_thickness: 1.0,
            image_placeholder_background: rgba_to_hsla(RgbaColor::rgb(0xee, 0xf2, 0xf6)),
            image_placeholder_border: rgba_to_hsla(RgbaColor::rgb(0xbd, 0xc8, 0xd4)),
            image_radius: 4.0,
            checkbox_unchecked_background: rgba_to_hsla(RgbaColor::WHITE),
            checkbox_unchecked_border: rgba_to_hsla(RgbaColor::MUTED),
            checkbox_checked_background: rgba_to_hsla(RgbaColor::LINK),
            checkbox_checked_foreground: rgba_to_hsla(RgbaColor::WHITE),
            checkbox_radius: 2.0,
            smart_chips: SmartChipPalette::light(),
        }
    }

    /// Default dark document block and inline tokens.
    pub fn dark() -> Self {
        Self {
            blockquote_rail: rgba_to_hsla(RgbaColor::rgb(0x3b, 0x43, 0x4b)),
            blockquote_rail_radius: 1.5,
            code_background: rgba_to_hsla(RgbaColor::rgb(0x1f, 0x26, 0x30)),
            code_border: rgba_to_hsla(RgbaColor::rgb(0x30, 0x36, 0x3d)),
            code_radius: 5.0,
            inline_code_background: rgba_to_hsla(RgbaColor::rgba(0x6e, 0x76, 0x81, 0x55)),
            inline_code_radius: 3.0,
            table_header_background: rgba_to_hsla(RgbaColor::rgb(0x1c, 0x22, 0x2b)),
            table_cell_background: rgba_to_hsla(RgbaColor::rgb(0x16, 0x1b, 0x22)),
            table_border: rgba_to_hsla(RgbaColor::rgb(0x30, 0x36, 0x3d)),
            rule_color: rgba_to_hsla(RgbaColor::rgb(0x30, 0x36, 0x3d)),
            rule_thickness: 1.0,
            image_placeholder_background: rgba_to_hsla(RgbaColor::rgb(0x1f, 0x26, 0x30)),
            image_placeholder_border: rgba_to_hsla(RgbaColor::rgb(0x3b, 0x43, 0x4b)),
            image_radius: 4.0,
            checkbox_unchecked_background: rgba_to_hsla(RgbaColor::rgb(0x16, 0x1b, 0x22)),
            checkbox_unchecked_border: rgba_to_hsla(RgbaColor::rgb(0x8b, 0x94, 0x9e)),
            checkbox_checked_background: rgba_to_hsla(RgbaColor::rgb(0x58, 0xa6, 0xff)),
            checkbox_checked_foreground: rgba_to_hsla(RgbaColor::rgb(0x0d, 0x11, 0x17)),
            checkbox_radius: 2.0,
            smart_chips: SmartChipPalette::dark(),
        }
    }
}

/// Interactive UI chrome tokens shared by floating popovers, menus, buttons, embedded cards,
/// inputs, and built-in extensions. Decoupled from document paper and code block tokens.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct UiTheme {
    /// UI chrome font family used for labels, badges, popovers, and buttons.
    pub font_family: SharedString,
    /// Monospace UI font family used for embedded source editors (such as Mermaid and LaTeX).
    pub mono_font_family: SharedString,
    /// Extra-small UI text size in pixels (captions, hints, badges, and compact control labels).
    pub text_xs: f32,
    /// Small UI text size in pixels (menu items, popover headings, and dialog labels).
    pub text_sm: f32,
    /// Extra-small UI spacing step in pixels (tight control gaps and compact padding).
    pub spacing_xs: f32,
    /// Small UI spacing step in pixels (default popover padding and item gaps).
    pub spacing_sm: f32,
    /// Medium UI spacing step in pixels (section padding and card separation).
    pub spacing_md: f32,
    /// Full pill corner radius in pixels for rounded badges and chips.
    pub pill_radius: f32,
    /// Background fill for floating popovers and menus.
    pub popover_background: Hsla,
    /// Border stroke color for floating popovers and menus.
    pub popover_border: Hsla,
    /// Corner radius for floating popovers and menus in pixels.
    pub popover_radius: f32,
    /// Elevation drop shadows for floating popovers and menus.
    pub popover_shadow: Vec<BoxShadow>,
    /// Subtle divider stroke separating sections inside popovers, menus, and cards.
    pub separator: Hsla,
    /// Background fill for hovered menu/list/grid items.
    pub item_hover_background: Hsla,
    /// Background fill for selected/active menu/list/grid items.
    pub item_selected_background: Hsla,
    /// Foreground color for selected/active menu/list/grid items.
    pub item_selected_foreground: Hsla,
    /// Background fill for secondary buttons, tabs, and header pills.
    pub control_background: Hsla,
    /// Hover background fill for secondary buttons, tabs, and header pills.
    pub control_hover_background: Hsla,
    /// Border stroke for secondary buttons, tabs, and header pills.
    pub control_border: Hsla,
    /// Foreground color for secondary buttons, tabs, and header pills.
    pub control_foreground: Hsla,
    /// Background fill for active/toggled secondary buttons and pills.
    pub control_active_background: Hsla,
    /// Border stroke for active/toggled secondary buttons and pills.
    pub control_active_border: Hsla,
    /// Foreground color for active/toggled secondary buttons and pills.
    pub control_active_foreground: Hsla,
    /// Corner radius for buttons, pills, and compact controls in pixels.
    pub control_radius: f32,
    /// Background fill for primary call-to-action buttons (such as Done).
    pub primary_background: Hsla,
    /// Foreground color for primary call-to-action buttons.
    pub primary_foreground: Hsla,
    /// Hover background fill for primary call-to-action buttons.
    pub primary_hover_background: Hsla,
    /// Background fill for embedded extension cards and detail previews.
    pub card_background: Hsla,
    /// Border stroke for embedded extension cards and detail previews.
    pub card_border: Hsla,
    /// Corner radius for embedded extension cards in pixels.
    pub card_radius: f32,
    /// Background fill for embedded text/code inputs inside popovers and cards.
    pub input_background: Hsla,
    /// Border stroke for embedded text/code inputs.
    pub input_border: Hsla,
    /// Border stroke for focused embedded inputs.
    pub input_focus_border: Hsla,
    /// Focus ring and active outline color for interactive editor controls.
    pub focus_ring: Hsla,
    /// Fill color for direct-manipulation handles (such as image resize handles).
    pub handle_background: Hsla,
    /// Border stroke for direct-manipulation handles.
    pub handle_border: Hsla,
    /// Foreground color for error messages and invalid states.
    pub danger_foreground: Hsla,
    /// Translucent background fill for error banners and panels.
    pub danger_background: Hsla,
    /// Border stroke for error banners and panels.
    pub danger_border: Hsla,
}

impl UiTheme {
    /// Default light UI chrome tokens.
    pub fn light() -> Self {
        let link = rgba_to_hsla(RgbaColor::LINK);
        Self {
            font_family: SharedString::from(".SystemUIFont"),
            mono_font_family: SharedString::from("monospace"),
            text_xs: 10.5,
            text_sm: 12.0,
            spacing_xs: 4.0,
            spacing_sm: 8.0,
            spacing_md: 12.0,
            pill_radius: 9999.0,
            popover_background: rgba_to_hsla(RgbaColor::WHITE),
            popover_border: rgba_to_hsla(RgbaColor::rgb(0xd0, 0xd7, 0xde)),
            popover_radius: 8.0,
            popover_shadow: vec![BoxShadow {
                color: rgba_to_hsla(RgbaColor::rgba(0x1f, 0x23, 0x28, 0x20)),
                offset: point(px(0.0), px(6.0)),
                blur_radius: px(16.0),
                spread_radius: px(0.0),
                inset: false,
            }],
            separator: rgba_to_hsla(RgbaColor::rgb(0xd8, 0xde, 0xe4)),
            item_hover_background: rgba_to_hsla(RgbaColor::rgb(0xf3, 0xf5, 0xf8)),
            item_selected_background: rgba_to_hsla(RgbaColor::rgba(0x0b, 0x57, 0xd0, 0x18)),
            item_selected_foreground: link,
            control_background: rgba_to_hsla(RgbaColor::WHITE),
            control_hover_background: rgba_to_hsla(RgbaColor::rgb(0xf3, 0xf5, 0xf8)),
            control_border: rgba_to_hsla(RgbaColor::rgb(0xd0, 0xd7, 0xde)),
            control_foreground: rgba_to_hsla(RgbaColor::MUTED),
            control_active_background: link.alpha(0.14),
            control_active_border: link,
            control_active_foreground: link,
            control_radius: 4.0,
            primary_background: link,
            primary_foreground: rgba_to_hsla(RgbaColor::WHITE),
            primary_hover_background: link.alpha(0.88),
            card_background: rgba_to_hsla(RgbaColor::rgb(0xf6, 0xf8, 0xfa)),
            card_border: rgba_to_hsla(RgbaColor::rgb(0xd0, 0xd7, 0xde)),
            card_radius: 6.0,
            input_background: rgba_to_hsla(RgbaColor::rgb(0xf6, 0xf8, 0xfa)),
            input_border: rgba_to_hsla(RgbaColor::rgb(0xd0, 0xd7, 0xde)),
            input_focus_border: link,
            focus_ring: link,
            handle_background: rgba_to_hsla(RgbaColor::WHITE),
            handle_border: link,
            danger_foreground: rgba_to_hsla(RgbaColor::rgb(0xcf, 0x22, 0x2e)),
            danger_background: rgba_to_hsla(RgbaColor::rgba(0xcf, 0x22, 0x2e, 0x14)),
            danger_border: rgba_to_hsla(RgbaColor::rgba(0xcf, 0x22, 0x2e, 0x4d)),
        }
    }

    /// Default dark UI chrome tokens.
    pub fn dark() -> Self {
        let accent = rgba_to_hsla(RgbaColor::rgb(0x58, 0xa6, 0xff));
        Self {
            font_family: SharedString::from(".SystemUIFont"),
            mono_font_family: SharedString::from("monospace"),
            text_xs: 10.5,
            text_sm: 12.0,
            spacing_xs: 4.0,
            spacing_sm: 8.0,
            spacing_md: 12.0,
            pill_radius: 9999.0,
            popover_background: rgba_to_hsla(RgbaColor::rgb(0x1c, 0x21, 0x28)),
            popover_border: rgba_to_hsla(RgbaColor::rgb(0x37, 0x3e, 0x47)),
            popover_radius: 8.0,
            popover_shadow: vec![BoxShadow {
                color: rgba_to_hsla(RgbaColor::rgba(0x00, 0x00, 0x00, 0x70)),
                offset: point(px(0.0), px(6.0)),
                blur_radius: px(16.0),
                spread_radius: px(0.0),
                inset: false,
            }],
            separator: rgba_to_hsla(RgbaColor::rgb(0x30, 0x36, 0x3d)),
            item_hover_background: rgba_to_hsla(RgbaColor::rgba(0x8b, 0x94, 0x9e, 0x1c)),
            item_selected_background: rgba_to_hsla(RgbaColor::rgba(0x38, 0x8b, 0xfd, 0x30)),
            item_selected_foreground: accent,
            control_background: rgba_to_hsla(RgbaColor::rgb(0x16, 0x1b, 0x22)),
            control_hover_background: rgba_to_hsla(RgbaColor::rgb(0x26, 0x2c, 0x36)),
            control_border: rgba_to_hsla(RgbaColor::rgb(0x37, 0x3e, 0x47)),
            control_foreground: rgba_to_hsla(RgbaColor::rgb(0x8b, 0x94, 0x9e)),
            control_active_background: accent.alpha(0.18),
            control_active_border: accent,
            control_active_foreground: accent,
            control_radius: 4.0,
            primary_background: accent,
            primary_foreground: rgba_to_hsla(RgbaColor::rgb(0x0d, 0x11, 0x17)),
            primary_hover_background: accent.alpha(0.88),
            card_background: rgba_to_hsla(RgbaColor::rgb(0x1f, 0x26, 0x30)),
            card_border: rgba_to_hsla(RgbaColor::rgb(0x30, 0x36, 0x3d)),
            card_radius: 6.0,
            input_background: rgba_to_hsla(RgbaColor::rgb(0x16, 0x1b, 0x22)),
            input_border: rgba_to_hsla(RgbaColor::rgb(0x30, 0x36, 0x3d)),
            input_focus_border: accent,
            focus_ring: accent,
            handle_background: rgba_to_hsla(RgbaColor::rgb(0x16, 0x1b, 0x22)),
            handle_border: accent,
            danger_foreground: rgba_to_hsla(RgbaColor::rgb(0xff, 0x7b, 0x72)),
            danger_background: rgba_to_hsla(RgbaColor::rgba(0xf8, 0x51, 0x49, 0x26)),
            danger_border: rgba_to_hsla(RgbaColor::rgba(0xf8, 0x51, 0x49, 0x66)),
        }
    }
}

/// Controls when Layer 5 scrollbars paint inside [`crate::gpui::element::RichDocumentElement`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollbarVisibility {
    /// Paint scrollbars whenever content overflows the viewport.
    #[default]
    Auto,
    /// Always paint scrollbars (shows a full-length thumb when content fits).
    Always,
    /// Never paint built-in canvas scrollbars.
    Hidden,
}

/// Visual and layout tokens for Layer 5 canvas scrollbars.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ScrollbarTheme {
    pub visibility: ScrollbarVisibility,
    pub thumb: Hsla,
    pub track: Option<Hsla>,
    pub width: f32,
    pub radius: f32,
}

impl ScrollbarTheme {
    /// Default light scrollbar tokens.
    pub fn light() -> Self {
        Self {
            visibility: ScrollbarVisibility::Auto,
            thumb: rgba_to_hsla(RgbaColor::rgba(0x59, 0x63, 0x6e, 0x66)),
            track: None,
            width: 7.0,
            radius: 3.5,
        }
    }

    /// Default dark scrollbar tokens.
    pub fn dark() -> Self {
        Self {
            visibility: ScrollbarVisibility::Auto,
            thumb: rgba_to_hsla(RgbaColor::rgba(0x8b, 0x94, 0x9e, 0x66)),
            track: None,
            width: 7.0,
            radius: 3.5,
        }
    }
}

/// Debug overlay diagnostic colors.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct DebugTheme {
    /// Debug overlay line bounding-box outline color.
    pub line_outline: Hsla,
    /// Debug overlay baseline rule color.
    pub baseline: Hsla,
}

impl DebugTheme {
    /// Default light debug overlay tokens.
    pub fn light() -> Self {
        Self {
            line_outline: rgba_to_hsla(RgbaColor::rgba(0x09, 0x69, 0xda, 0x55)),
            baseline: rgba_to_hsla(RgbaColor::rgba(0xcf, 0x22, 0x2e, 0x77)),
        }
    }

    /// Default dark debug overlay tokens.
    pub fn dark() -> Self {
        Self {
            line_outline: rgba_to_hsla(RgbaColor::rgba(0x58, 0xa6, 0xff, 0x66)),
            baseline: rgba_to_hsla(RgbaColor::rgba(0xff, 0x7b, 0x72, 0x88)),
        }
    }
}

trait ErasedExtensionTheme: fmt::Debug {
    fn as_any(&self) -> &dyn Any;
    fn eq_erased(&self, other: &dyn ErasedExtensionTheme) -> bool;
}

impl<T: fmt::Debug + PartialEq + 'static> ErasedExtensionTheme for T {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn eq_erased(&self, other: &dyn ErasedExtensionTheme) -> bool {
        other
            .as_any()
            .downcast_ref::<T>()
            .is_some_and(|other_value| self == other_value)
    }
}

/// Typed storage for extension-specific themes attached to a [`RichTheme`].
#[derive(Clone, Default)]
struct ExtensionThemeMap {
    entries: HashMap<TypeId, Arc<dyn ErasedExtensionTheme>>,
}

impl fmt::Debug for ExtensionThemeMap {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug_list = formatter.debug_list();
        for entry in self.entries.values() {
            debug_list.entry(entry);
        }
        debug_list.finish()
    }
}

impl PartialEq for ExtensionThemeMap {
    fn eq(&self, other: &Self) -> bool {
        if self.entries.len() != other.entries.len() {
            return false;
        }
        self.entries.iter().all(|(type_id, value)| {
            other
                .entries
                .get(type_id)
                .is_some_and(|other_value| value.eq_erased(other_value.as_ref()))
        })
    }
}

/// Complete visual token set controlling all painted surfaces, document blocks, UI chrome,
/// scrollbars, and typed extension themes in [`crate::gpui::element::RichDocumentElement`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RichTheme {
    /// Document canvas, typography, highlights, and caret tokens.
    pub canvas: CanvasTheme,
    /// Continuous paper sheet border, radius, and shadow tokens.
    pub paper: PaperTheme,
    /// Built-in document block and inline content tokens.
    pub blocks: BlockTheme,
    /// Interactive UI chrome tokens shared by popovers, menus, controls, cards, and extensions.
    pub ui: UiTheme,
    /// Layer 5 canvas scrollbar tokens.
    pub scrollbar: ScrollbarTheme,
    /// Debug baseline and line-box overlay tokens.
    pub debug: DebugTheme,
    extensions: ExtensionThemeMap,
}

impl Default for RichTheme {
    fn default() -> Self {
        Self::light()
    }
}

impl RichTheme {
    /// Default light document and UI theme.
    pub fn light() -> Self {
        Self {
            canvas: CanvasTheme::light(),
            paper: PaperTheme::light(),
            blocks: BlockTheme::light(),
            ui: UiTheme::light(),
            scrollbar: ScrollbarTheme::light(),
            debug: DebugTheme::light(),
            extensions: ExtensionThemeMap::default(),
        }
    }

    /// High-contrast dark document and UI theme.
    pub fn dark() -> Self {
        Self {
            canvas: CanvasTheme::dark(),
            paper: PaperTheme::dark(),
            blocks: BlockTheme::dark(),
            ui: UiTheme::dark(),
            scrollbar: ScrollbarTheme::dark(),
            debug: DebugTheme::dark(),
            extensions: ExtensionThemeMap::default(),
        }
    }

    /// Derives a [`RichTheme`] from a `gpui-kit` base [`gpui_kit::base::Theme`], mapping its
    /// semantic color, radius, typography, and shadow tokens across every domain.
    pub fn from_gpui_theme(theme: &GpuiBaseTheme) -> Self {
        let is_dark = theme.appearance == ThemeAppearance::Dark;
        let mut resolved = if is_dark { Self::dark() } else { Self::light() };
        let colors = &theme.tokens.colors;
        let radius = &theme.tokens.radius;
        let spacing = &theme.tokens.spacing;
        let typography = &theme.tokens.typography;
        let shadow = &theme.tokens.shadow;

        // Canvas & document text tokens
        resolved.canvas.surface_background = colors.surface;
        resolved.canvas.desk_background = if colors.background != colors.surface || is_dark {
            colors.background
        } else {
            colors.muted
        };
        resolved.canvas.text = colors.surface_foreground;
        resolved.canvas.inverse_text = colors.surface;
        resolved.canvas.muted_text = colors.muted_foreground;
        resolved.canvas.selection_background = colors.selection;
        resolved.canvas.caret_color = colors.primary;
        resolved.canvas.accent = colors.primary;
        resolved.canvas.accent_foreground = colors.primary_foreground;

        // Paper sheet chrome tokens
        resolved.paper.border = colors.border;
        resolved.paper.radius = f32::from(radius.sm);
        if !shadow.sm.is_empty() {
            resolved.paper.shadow = shadow.sm.clone();
        }

        // Document block tokens
        resolved.blocks.blockquote_rail = colors.border;
        resolved.blocks.code_background = colors.muted;
        resolved.blocks.code_border = colors.border;
        resolved.blocks.code_radius = f32::from(radius.md).max(2.0);
        resolved.blocks.inline_code_background = colors.muted.alpha(0.65);
        resolved.blocks.inline_code_radius = f32::from(radius.sm);
        resolved.blocks.table_header_background = colors.muted;
        resolved.blocks.table_cell_background = colors.surface;
        resolved.blocks.table_border = colors.border;
        resolved.blocks.rule_color = colors.border;
        resolved.blocks.image_placeholder_background = colors.muted;
        resolved.blocks.image_placeholder_border = colors.border;
        resolved.blocks.image_radius = f32::from(radius.sm).max(2.0);
        resolved.blocks.checkbox_unchecked_background = colors.surface;
        resolved.blocks.checkbox_unchecked_border = colors.muted_foreground;
        resolved.blocks.checkbox_checked_background = colors.primary;
        resolved.blocks.checkbox_checked_foreground = colors.primary_foreground;

        // Interactive UI chrome tokens
        if !typography.sans.is_empty() {
            resolved.ui.font_family = typography.sans.clone();
        }
        if !typography.mono.is_empty() {
            resolved.ui.mono_font_family = typography.mono.clone();
        }
        resolved.ui.text_xs = f32::from(typography.xs.size).max(8.0);
        resolved.ui.text_sm = f32::from(typography.sm.size).max(9.0);
        resolved.ui.spacing_xs = f32::from(spacing.xs).max(2.0);
        resolved.ui.spacing_sm = f32::from(spacing.sm).max(4.0);
        resolved.ui.spacing_md = f32::from(spacing.md).max(6.0);
        resolved.ui.pill_radius = f32::from(radius.full).max(0.0);
        resolved.ui.popover_background = colors.surface;
        resolved.ui.popover_border = colors.border;
        resolved.ui.popover_radius = f32::from(radius.lg);
        if !shadow.md.is_empty() {
            resolved.ui.popover_shadow = shadow.md.clone();
        }
        resolved.ui.separator = colors.border;
        resolved.ui.item_hover_background = colors.accent;
        resolved.ui.item_selected_background = colors.selection;
        resolved.ui.item_selected_foreground = colors.primary;
        resolved.ui.control_background = colors.surface;
        resolved.ui.control_hover_background = colors.accent;
        resolved.ui.control_border = colors.border;
        resolved.ui.control_foreground = colors.muted_foreground;
        resolved.ui.control_active_background =
            colors.primary.alpha(if is_dark { 0.18 } else { 0.14 });
        resolved.ui.control_active_border = colors.primary;
        resolved.ui.control_active_foreground = colors.primary;
        resolved.ui.control_radius = f32::from(radius.sm).max(3.0);
        resolved.ui.primary_background = colors.primary;
        resolved.ui.primary_foreground = colors.primary_foreground;
        resolved.ui.primary_hover_background = colors.primary.alpha(0.88);
        resolved.ui.card_background = colors.muted;
        resolved.ui.card_border = colors.border;
        resolved.ui.card_radius = f32::from(radius.md);
        resolved.ui.input_background = colors.muted;
        resolved.ui.input_border = colors.input;
        resolved.ui.input_focus_border = colors.ring;
        resolved.ui.focus_ring = colors.ring;
        resolved.ui.handle_background = colors.surface;
        resolved.ui.handle_border = colors.primary;
        resolved.ui.danger_foreground = colors.destructive;
        resolved.ui.danger_background = colors.destructive.alpha(if is_dark { 0.18 } else { 0.10 });
        resolved.ui.danger_border = colors.destructive.alpha(if is_dark { 0.45 } else { 0.35 });

        // Scrollbar tokens
        resolved.scrollbar.thumb = colors.muted_foreground.alpha(0.4);
        resolved
    }

    /// Reads the active [`gpui_kit::base::Theme`] global from `cx` and adapts it into a [`RichTheme`].
    pub fn from_app(cx: &App) -> Self {
        let base_theme = GpuiBaseTheme::global(cx);
        Self::from_gpui_theme(&base_theme)
    }

    /// Builder method attaching a typed extension theme value to this [`RichTheme`].
    pub fn with_extension_theme<T: fmt::Debug + PartialEq + 'static>(mut self, theme: T) -> Self {
        self.set_extension_theme(theme);
        self
    }

    /// Inserts or replaces a typed extension theme value keyed by its concrete type `T`.
    pub fn set_extension_theme<T: fmt::Debug + PartialEq + 'static>(&mut self, theme: T) {
        self.extensions
            .entries
            .insert(TypeId::of::<T>(), Arc::new(theme));
    }

    /// Removes the typed extension theme of type `T`, returning true when an entry existed.
    pub fn remove_extension_theme<T: 'static>(&mut self) -> bool {
        self.extensions.entries.remove(&TypeId::of::<T>()).is_some()
    }

    /// Returns a reference to the attached extension theme of type `T`, if present.
    pub fn extension_theme<T: 'static>(&self) -> Option<&T> {
        self.extensions
            .entries
            .get(&TypeId::of::<T>())
            .and_then(|entry| entry.as_any().downcast_ref::<T>())
    }

    /// Returns true when the active document surface is dark.
    pub fn is_dark(&self) -> bool {
        if self.canvas.surface_background.a > 0.0 {
            self.canvas.surface_background.l < 0.5
        } else {
            self.ui.popover_background.l < 0.5
        }
    }

    /// Maps document text colors into the active theme as a display-only transform:
    /// semantic defaults (`BLACK`/`#000000`, `WHITE`/`#ffffff`, `MUTED`, `LINK`) resolve to theme
    /// tokens, grayscale tones invert across the dark surface ramp in dark mode, and low-lightness
    /// chromatic colors lift lightness while preserving hue.
    pub fn resolve_text_color(&self, color: RgbaColor) -> Hsla {
        if color == RgbaColor::BLACK || color == RgbaColor::rgb(0x00, 0x00, 0x00) {
            return self.canvas.text;
        }
        if color == RgbaColor::WHITE {
            return self.canvas.inverse_text;
        }
        if color == RgbaColor::MUTED {
            return self.canvas.muted_text;
        }
        if color == RgbaColor::LINK {
            return self.canvas.link;
        }

        let mut resolved = rgba_to_hsla(color);
        if self.is_dark() {
            if resolved.s <= 0.08 {
                resolved.l = self.canvas.text.l
                    + (self.canvas.inverse_text.l - self.canvas.text.l) * resolved.l;
            } else if resolved.l < 0.55 {
                resolved.l = (1.0 - resolved.l).clamp(0.58, 0.82);
            }
        }
        resolved
    }

    /// Maps the default inline-code background to [`BlockTheme::inline_code_background`] and caps
    /// inline highlight opacity at [`CanvasTheme::highlight_max_opacity`] so selection and themed
    /// text stay legible.
    pub fn resolve_inline_background(&self, background: RgbaColor, inline_code: bool) -> Hsla {
        if inline_code && background == RgbaColor::INLINE_CODE_BG {
            self.blocks.inline_code_background
        } else {
            let mut resolved = rgba_to_hsla(background);
            resolved.a = resolved.a.min(self.canvas.highlight_max_opacity);
            resolved
        }
    }

    /// Maps the default table border color to [`BlockTheme::table_border`] while preserving custom
    /// table borders.
    pub fn resolve_table_border(&self, border_color: RgbaColor) -> Hsla {
        if border_color == TableBorderStyle::default().color {
            self.blocks.table_border
        } else {
            rgba_to_hsla(border_color)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    struct SampleExtensionTheme {
        tint: Hsla,
        radius: f32,
    }

    #[test]
    fn dark_theme_inverts_grayscale_ramp_and_lifts_dark_chromatic_colors() {
        let light = RichTheme::light();
        let dark = RichTheme::dark();

        assert!(!light.is_dark());
        assert!(dark.is_dark());

        // Grayscale tones invert monotonically across dark theme lightness.
        let black = dark.resolve_text_color(RgbaColor::rgb(0x00, 0x00, 0x00));
        let dark_gray = dark.resolve_text_color(RgbaColor::rgb(0x33, 0x33, 0x33));
        let mid_gray = dark.resolve_text_color(RgbaColor::rgb(0x80, 0x80, 0x80));
        let light_gray = dark.resolve_text_color(RgbaColor::rgb(0xdd, 0xdd, 0xdd));
        let white = dark.resolve_text_color(RgbaColor::rgb(0xff, 0xff, 0xff));
        assert!(black.l > dark_gray.l);
        assert!(dark_gray.l > mid_gray.l);
        assert!(mid_gray.l > light_gray.l);
        assert!(light_gray.l > white.l);

        // Dark chromatic text lifts lightness in dark mode while preserving hue and literal light mode.
        let deep_green = RgbaColor::rgb(0x16, 0x65, 0x34);
        let light_green = light.resolve_text_color(deep_green);
        let dark_green = dark.resolve_text_color(deep_green);
        assert!((light_green.h - dark_green.h).abs() < 0.01);
        assert!(light_green.l < 0.35);
        assert!(dark_green.l >= 0.58);
    }

    #[test]
    fn paper_and_ui_tokens_are_decoupled_and_gpui_theme_syncs_all_domains() {
        let mut base = GpuiBaseTheme::default();
        base.tokens.typography.sans = SharedString::from("Inter");
        base.tokens.typography.mono = SharedString::from("JetBrains Mono");
        base.tokens.typography.xs.size = px(11.0);
        base.tokens.typography.sm.size = px(13.0);
        base.tokens.spacing.xs = px(5.0);
        base.tokens.spacing.sm = px(9.0);
        base.tokens.spacing.md = px(14.0);
        base.tokens.radius.sm = px(2.0);
        base.tokens.radius.md = px(7.0);
        base.tokens.radius.lg = px(11.0);
        base.tokens.radius.full = px(512.0);
        base.tokens.colors.destructive = rgba_to_hsla(RgbaColor::rgb(0xde, 0x22, 0x33));
        base.tokens.colors.ring = rgba_to_hsla(RgbaColor::rgb(0x11, 0x66, 0xee));

        let mut theme = RichTheme::from_gpui_theme(&base);
        assert_eq!(theme.ui.font_family.as_ref(), "Inter");
        assert_eq!(theme.ui.mono_font_family.as_ref(), "JetBrains Mono");
        assert_eq!(theme.ui.text_xs, 11.0);
        assert_eq!(theme.ui.text_sm, 13.0);
        assert_eq!(theme.ui.spacing_xs, 5.0);
        assert_eq!(theme.ui.spacing_sm, 9.0);
        assert_eq!(theme.ui.spacing_md, 14.0);
        assert_eq!(theme.paper.radius, 2.0);
        assert_eq!(theme.ui.card_radius, 7.0);
        assert_eq!(theme.ui.popover_radius, 11.0);
        assert_eq!(theme.ui.pill_radius, 512.0);
        assert_eq!(theme.ui.danger_foreground, base.tokens.colors.destructive);
        assert_eq!(theme.ui.focus_ring, base.tokens.colors.ring);

        let original_popover_border = theme.ui.popover_border;
        theme.paper.border = gpui_kit::transparent_black();
        assert_eq!(theme.ui.popover_border, original_popover_border);
    }

    #[test]
    fn typed_extension_themes_roundtrip_and_compare_by_value() {
        let sample = SampleExtensionTheme {
            tint: rgba_to_hsla(RgbaColor::rgb(0x22, 0x88, 0x44)),
            radius: 6.0,
        };
        let first = RichTheme::light().with_extension_theme(sample.clone());
        let second = RichTheme::light().with_extension_theme(sample.clone());
        let different = RichTheme::light().with_extension_theme(SampleExtensionTheme {
            tint: sample.tint,
            radius: 10.0,
        });

        assert_eq!(
            first.extension_theme::<SampleExtensionTheme>(),
            Some(&sample)
        );
        assert_eq!(first, second);
        assert_ne!(first, different);

        let mut cleared = first;
        assert!(cleared.remove_extension_theme::<SampleExtensionTheme>());
        assert_eq!(cleared.extension_theme::<SampleExtensionTheme>(), None);
        assert_eq!(cleared, RichTheme::light());
    }
}
