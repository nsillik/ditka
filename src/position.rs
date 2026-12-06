// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

//! Source-line anchors shared by the rendered and raw views.
//!
//! Use the same parser/options as GPUI Base so top-level block indices agree.
//! Within a multi-line block, weight each source line by its estimated wrapping.
//! This is deliberately a source anchor, never a percentage of the whole document.
use markdown::{ParseOptions, mdast::Node};
use std::ops::Range;

#[derive(Debug)]
pub struct SourceMap {
    source: String,
    line_starts: Vec<usize>,
    blocks: Vec<Block>,
}

#[derive(Debug)]
struct Block {
    bytes: Range<usize>,
    lines: Range<usize>,
    code: bool,
    table: bool,
}

impl SourceMap {
    pub fn new(source: &str) -> Self {
        let mut options = ParseOptions::gfm();
        options.constructs.math_text = true;
        options.constructs.math_flow = true;
        let ast = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            markdown::to_mdast(source, &options)
        }));
        let mut line_starts = vec![0];
        line_starts.extend(source.match_indices('\n').map(|(i, _)| i + 1));
        let blocks = match ast {
            Ok(Ok(Node::Root(root))) => root
                .children
                .iter()
                .filter_map(|node| {
                    let position = node.position()?;
                    Some(Block {
                        bytes: position.start.offset..position.end.offset,
                        lines: position.start.line.saturating_sub(1)..position.end.line,
                        code: matches!(node, Node::Code(_) | Node::Math(_)),
                        table: matches!(node, Node::Table(_)),
                    })
                })
                .collect(),
            _ => vec![Block {
                bytes: 0..source.len(),
                lines: 0..line_starts.len(),
                code: false,
                table: false,
            }],
        };
        Self {
            source: source.into(),
            line_starts,
            blocks,
        }
    }

    pub fn source(&self) -> &str {
        &self.source
    }
    pub fn line_at(&self, offset: usize) -> usize {
        self.line_starts
            .partition_point(|&start| start <= offset.min(self.source.len()))
            .saturating_sub(1)
    }
    pub fn line_start(&self, line: usize) -> usize {
        self.line_starts[line.min(self.line_starts.len() - 1)]
    }
    fn line(&self, line: usize) -> &str {
        let start = self.line_start(line);
        let end = self
            .line_starts
            .get(line + 1)
            .copied()
            .unwrap_or(self.source.len());
        self.source[start..end].trim_end_matches(['\r', '\n'])
    }
    fn weighted_lines(&self, block: &Block, columns: f32) -> Vec<(usize, f32)> {
        let fenced = block.code
            && self
                .line(block.lines.start)
                .trim_start()
                .starts_with(['`', '~', '$']);
        let mut lines = Vec::new();
        for line in block.lines.clone() {
            let text = self.line(line);
            if fenced
                && (line == block.lines.start
                    || (line + 1 == block.lines.end
                        && text.trim_start().starts_with(['`', '~', '$'])))
            {
                continue;
            }
            // GFM table separator has no corresponding rendered row.
            if block.table && line == block.lines.start + 1 {
                continue;
            }
            if text.is_empty() {
                continue;
            }
            let width = text.chars().count() as f32;
            let weight = if block.code || block.table {
                1.
            } else {
                (width / columns.max(1.)).ceil().max(1.)
            };
            lines.push((line, weight));
        }
        if lines.is_empty() {
            lines.push((block.lines.start, 1.));
        }
        lines
    }

    /// Return the source line beneath the top of the reader's viewport.
    pub fn offset_at(&self, block_ix: usize, fraction: f32, columns: f32) -> usize {
        let Some(block) = self.blocks.get(block_ix) else {
            return self.source.len();
        };
        let lines = self.weighted_lines(block, columns);
        let total: f32 = lines.iter().map(|(_, weight)| weight).sum();
        let mut target = fraction.clamp(0., 0.999_999) * total;
        for (line, weight) in &lines {
            if target < *weight {
                let text = self.line(*line);
                let char_index =
                    ((target.floor() / *weight) * text.chars().count() as f32) as usize;
                let column = text
                    .char_indices()
                    .nth(char_index)
                    .map(|(byte, _)| byte)
                    .unwrap_or(0);
                return (self.line_start(*line) + column).max(block.bytes.start);
            }
            target -= weight;
        }
        self.line_start(lines.last().unwrap().0)
    }

    /// Convert a source offset into a rendered block and an in-block fraction.
    pub fn location(&self, offset: usize, columns: f32) -> (usize, f32) {
        if self.blocks.is_empty() {
            return (0, 0.);
        }
        let offset = offset.min(self.source.len());
        let ix = self
            .blocks
            .partition_point(|block| block.bytes.end <= offset)
            .min(self.blocks.len() - 1);
        let block = &self.blocks[ix];
        let line = self.line_at(offset);
        let lines = self.weighted_lines(block, columns);
        let total: f32 = lines.iter().map(|(_, weight)| weight).sum();
        let mut before: f32 = lines
            .iter()
            .take_while(|(row, _)| *row < line)
            .map(|(_, weight)| weight)
            .sum();
        if let Some((_, weight)) = lines.iter().find(|(row, _)| *row == line) {
            let text = self.line(line);
            let column = offset.saturating_sub(self.line_start(line)).min(text.len());
            if text.is_char_boundary(column) && !text.is_empty() {
                before +=
                    weight * text[..column].chars().count() as f32 / text.chars().count() as f32;
            }
        }
        (ix, (before / total).clamp(0., 0.999_999))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_headings_lists_tables_and_fences_to_source_lines() {
        let source = "# Title\n\nText.\n\n- one\n- two\n\n```rust\nfirst\nsecond\n```\n\n| A | B |\n| - | - |\n| x | y |\n";
        let map = SourceMap::new(source);
        assert_eq!(map.blocks.len(), 5);
        assert_eq!(map.line_at(map.offset_at(2, 0.75, 70.)), 5);
        assert_eq!(map.line_at(map.offset_at(3, 0., 70.)), 8);
        assert_eq!(map.line_at(map.offset_at(3, 0.75, 70.)), 9);
        assert_eq!(map.line_at(map.offset_at(4, 0.75, 70.)), 14);
        assert_eq!(map.location(source.find("second").unwrap(), 70.), (3, 0.5));
    }
    #[test]
    fn unicode_and_blank_lines_have_valid_offsets() {
        let map = SourceMap::new("# 世界\n\n🦀 first\nsecond\n");
        let offset = map.offset_at(1, 0.7, 70.);
        assert_eq!(&map.source()[offset..], "second\n");
        assert!(map.source().is_char_boundary(offset));
        assert_eq!(map.location(9, 70.).0, 1);
        assert_eq!(SourceMap::new("").offset_at(0, 0., 70.), 0);
    }
    #[test]
    fn long_source_lines_get_wrapping_weight() {
        let source = format!("{}\nshort\n", "word ".repeat(100));
        let map = SourceMap::new(&source);
        let offset = map.offset_at(0, 0.5, 70.);
        assert!(offset > 0);
        assert_eq!(map.line_at(offset), 0);
        assert!(map.source().is_char_boundary(offset));
        assert_eq!(map.line_at(map.offset_at(0, 0.99, 70.)), 1);
    }
}
