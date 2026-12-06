// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

//! Native Mermaid blocks. GPUI's asset loader keeps layout/rasterization off
//! the UI thread and wakes the reader when a diagram is ready.
use crate::theme::Palette;
use anyhow::{Result, ensure};
use gpui_kit::{
    base::{
        TestSupportExt, Theme, ThemeAppearance,
        text::{
            MarkdownExtensions, MarkdownNode, MarkdownParseContext, MarkdownPlugin, markdown_ast,
        },
    },
    *,
};
use mermaid_rs_renderer::{
    LayoutConfig, compute_layout, measure_svg_dimensions, parse_mermaid_strict, render_svg,
};
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

const MAX_SOURCE_BYTES: usize = 64 * 1024;
const MAX_PIXELS: f32 = 4_000_000.;

#[derive(Clone, PartialEq, Eq, serde::Deserialize, Action)]
#[action(namespace = ditka, no_json)]
pub struct CommentDiagram {
    pub range: std::ops::Range<usize>,
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct DiagramSource {
    owner: EntityId,
    code: SharedString,
    dark: bool,
}

pub struct Mermaid {
    pub extensions: MarkdownExtensions,
    assets: Arc<Mutex<HashSet<DiagramSource>>>,
}

impl Mermaid {
    pub fn new(owner: EntityId) -> Self {
        let assets = Arc::new(Mutex::new(HashSet::new()));
        Self {
            extensions: MarkdownExtensions::default().plugin(MermaidPlugin {
                owner,
                assets: assets.clone(),
            }),
            assets,
        }
    }

    /// Keep unchanged diagrams across mode switches and edits; discard images
    /// removed from the document. Each window owns its assets independently.
    pub fn retain_source(&self, source: &str, cx: &mut App) {
        self.assets.lock().unwrap().retain(|key| {
            let keep = source.contains(key.code.as_ref());
            if !keep {
                cx.remove_asset::<DiagramAsset>(key);
            }
            keep
        });
    }

    pub fn clear(&self, cx: &mut App) {
        for key in self.assets.lock().unwrap().drain() {
            cx.remove_asset::<DiagramAsset>(&key);
        }
    }
}

struct MermaidPlugin {
    owner: EntityId,
    assets: Arc<Mutex<HashSet<DiagramSource>>>,
}

impl MarkdownPlugin for MermaidPlugin {
    fn name(&self) -> &str {
        "ditka-mermaid"
    }
    fn is_block(&self) -> bool {
        true
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let markdown_ast::Node::Code(code) = node else {
            return None;
        };
        if !code
            .lang
            .as_deref()
            .is_some_and(|lang| lang.eq_ignore_ascii_case("mermaid"))
        {
            return None;
        }
        Some(
            MarkdownNode::new(self.name(), SharedString::from(code.value.clone()))
                .text(code.value.clone())
                .markdown(cx.node_source(node).unwrap_or(&code.value).to_string())
                .accessibility_label(format!("Mermaid diagram: {}", code.value)),
        )
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let dark = Theme::global(cx).appearance == ThemeAppearance::Dark;
        let p = Palette::new(dark);
        let key = DiagramSource {
            owner: self.owner,
            code: node.data::<SharedString>().unwrap().clone(),
            dark,
        };
        self.assets.lock().unwrap().insert(key.clone());
        let content = match window.use_asset::<DiagramAsset>(&key, cx) {
            Some(Ok(diagram)) => div()
                .w_full()
                .flex()
                .justify_center()
                .py(px(12.))
                .child(
                    img(diagram.image.clone())
                        .w_full()
                        .max_w(px(diagram.width))
                        .aspect_ratio(diagram.width / diagram.height),
                )
                .into_any_element(),
            status => {
                let message: SharedString = match status {
                    Some(Err(error)) => format!("Couldn't render Mermaid: {error}").into(),
                    _ => "Rendering diagram…".into(),
                };
                div()
                    .w_full()
                    .p(px(16.))
                    .bg(p.code)
                    .rounded(px(4.))
                    .child(
                        div()
                            .font_family(".SystemUIFont")
                            .text_size(px(12.))
                            .text_color(p.muted)
                            .mb(px(8.))
                            .child(message),
                    )
                    .child(
                        div()
                            .font_family("Menlo")
                            .text_size(px(14.))
                            .line_height(relative(1.5))
                            .text_color(p.ink)
                            .child(key.code),
                    )
                    .into_any_element()
            }
        };
        let range = node.source_range();
        div()
            .id(("mermaid", range.as_ref().map_or(0, |range| range.start)))
            .test_support()
            .w_full()
            .child(content)
            .on_click(move |_, window, cx| {
                if let Some(range) = &range {
                    window.dispatch_action(
                        Box::new(CommentDiagram {
                            range: range.clone(),
                        }),
                        cx,
                    );
                }
            })
    }
}

struct DiagramAsset;

#[derive(Debug)]
struct DiagramImage {
    image: Arc<RenderImage>,
    width: f32,
    height: f32,
}

impl Asset for DiagramAsset {
    type Source = DiagramSource;
    type Output = std::result::Result<Arc<DiagramImage>, SharedString>;

    fn load(
        source: Self::Source,
        _: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        async move {
            // Malformed third-party parser input must not take down the editor.
            std::panic::catch_unwind(|| compile(&source.code, source.dark))
                .map_err(|_| SharedString::from("the diagram renderer failed"))?
                .map(Arc::new)
                .map_err(|error| error.to_string().into())
        }
    }
}

fn diagram_theme(dark: bool) -> mermaid_rs_renderer::theme::Theme {
    use mermaid_rs_renderer::theme::Theme;
    let p = Palette::new(dark);
    let color = |c: Hsla| {
        let c = Rgba::from(c);
        format!(
            "#{:02x}{:02x}{:02x}",
            (c.r * 255.).round() as u8,
            (c.g * 255.).round() as u8,
            (c.b * 255.).round() as u8
        )
    };
    let mut theme = if dark { Theme::dark() } else { Theme::modern() };
    theme.font_family = "Helvetica, Arial, sans-serif".into();
    theme.font_size = 16.;
    theme.background = color(p.paper);
    theme.primary_color = color(p.code);
    theme.secondary_color = color(p.faint);
    theme.tertiary_color = color(p.paper);
    theme.primary_text_color = color(p.ink);
    theme.text_color = color(p.ink);
    theme.primary_border_color = color(p.muted);
    theme.line_color = color(p.muted);
    theme.edge_label_background = color(p.paper);
    theme.cluster_background = color(p.code);
    theme.cluster_border = color(p.faint);
    theme.sequence_actor_fill = color(p.code);
    theme.sequence_actor_border = color(p.muted);
    theme.sequence_actor_line = color(p.muted);
    theme.sequence_note_fill = color(p.code);
    theme.sequence_note_border = color(p.accent);
    theme.sequence_activation_fill = color(p.faint);
    theme.sequence_activation_border = color(p.muted);
    theme.pie_title_text_color = color(p.ink);
    theme.pie_legend_text_color = color(p.ink);
    theme.git_commit_label_color = color(p.ink);
    theme.git_commit_label_background = color(p.code);
    theme.git_tag_label_color = color(p.ink);
    theme.git_tag_label_background = color(p.code);
    theme.git_tag_label_border = color(p.muted);
    theme
}

fn compile(source: &str, dark: bool) -> Result<DiagramImage> {
    ensure!(
        source.len() <= MAX_SOURCE_BYTES,
        "diagram exceeds the 64 KiB source limit"
    );
    let parsed = parse_mermaid_strict(source)?;
    ensure!(
        parsed.graph.nodes.len() <= 256
            && parsed.graph.edges.len() <= 512
            && parsed.graph.subgraphs.len() <= 64,
        "diagram is too large to preview"
    );
    let theme = diagram_theme(dark);
    let config = LayoutConfig::default();
    let layout = compute_layout(&parsed.graph, &theme, &config);
    if let mermaid_rs_renderer::layout::DiagramData::Error(error) = &layout.diagram {
        anyhow::bail!("{}", error.message);
    }
    let dimensions = measure_svg_dimensions(&layout, &config, None);
    let (width, height) = (dimensions.width, dimensions.height);
    ensure!(
        width.is_finite() && height.is_finite() && width > 0. && height > 0.,
        "invalid diagram dimensions"
    );
    let svg = render_svg(&layout, &theme, &config);
    // Rasterize at Retina resolution, bounded in both area and longest side.
    let scale = 2.0_f32
        .min((MAX_PIXELS / (width * height)).sqrt())
        .min(4096. / width.max(height));
    let renderer = SvgRenderer::new(Arc::new(()));
    let tree = renderer.parse_svg(svg.as_bytes())?;
    let image = renderer.render_parsed(
        &tree,
        SvgSize::ExactSize(size(
            DevicePixels((width * scale).round().max(1.) as i32),
            DevicePixels((height * scale).round().max(1.) as i32),
        )),
    )?;
    Ok(DiagramImage {
        image,
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn renders_common_diagrams_in_both_appearances() {
        for source in [
            "flowchart TD\n A[Person] <--> B[Builder]\n B --> C{Ready?}\n C -->|yes| D[Ship]\n C -->|no| B",
            "sequenceDiagram\n participant A as Agent\n participant U as User\n A->>U: Review\n U-->>A: Approved",
            "stateDiagram-v2\n [*] --> Reading\n Reading --> Editing\n Editing --> Reading",
            "classDiagram\n Animal <|-- Duck\n Animal : +int age",
            "erDiagram\n USER ||--o{ COMMENT : writes",
            "pie title Results\n \"Passed\" : 8\n \"Failed\" : 2",
        ] {
            let light = compile(source, false).unwrap();
            let dark = compile(source, true).unwrap();
            assert!(light.width > 0. && light.height > 0.);
            assert_ne!(light.image.as_bytes(0), dark.image.as_bytes(0));
            let size = light.image.size(0);
            assert!(size.width.0 as f32 * size.height.0 as f32 <= MAX_PIXELS + 8192.);
        }
    }

    #[test]
    fn invalid_and_oversized_diagrams_return_errors() {
        assert!(compile("not a diagram", false).is_err());
        assert!(compile("flowchart TD\n subgraph unfinished\n A --> B", false).is_err());
        assert!(compile(&"x".repeat(MAX_SOURCE_BYTES + 1), false).is_err());
        let large = format!(
            "flowchart TD\n{}",
            (0..257)
                .map(|i| format!("n{i}[Node]\n"))
                .collect::<String>()
        );
        assert!(
            compile(&large, false)
                .unwrap_err()
                .to_string()
                .contains("too large")
        );
    }

    #[cfg(feature = "ui-tests")]
    #[gpui_kit::test]
    fn assets_are_cached_and_released_per_document(cx: &mut TestAppContext) {
        let (owner, mermaid, key) = cx.update(|cx| {
            let owner = cx.new(|_| ());
            let mermaid = Mermaid::new(owner.entity_id());
            let key = DiagramSource {
                owner: owner.entity_id(),
                code: "flowchart LR\n A --> B".into(),
                dark: false,
            };
            mermaid.assets.lock().unwrap().insert(key.clone());
            assert!(cx.fetch_asset::<DiagramAsset>(&key).is_none());
            (owner, mermaid, key)
        });
        cx.run_until_parked();
        cx.update(|cx| {
            let first = cx.fetch_asset::<DiagramAsset>(&key).unwrap().unwrap();
            mermaid.retain_source("```mermaid\nflowchart LR\n A --> B\n```", cx);
            let second = cx.fetch_asset::<DiagramAsset>(&key).unwrap().unwrap();
            assert!(Arc::ptr_eq(&first, &second));
            mermaid.retain_source("No diagrams remain", cx);
            assert!(!cx.has_asset::<DiagramAsset>(&key));
            mermaid.assets.lock().unwrap().insert(key.clone());
            cx.fetch_asset::<DiagramAsset>(&key);
            mermaid.clear(cx);
            assert!(!cx.has_asset::<DiagramAsset>(&key));
        });
        drop(owner);
    }
}
