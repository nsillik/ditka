// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

//! Private, per-document annotations. Markdown files are never modified here.
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    ops::Range,
    path::{Path, PathBuf},
};

fn overlapping_match_starts(source: &str, quote: &str) -> impl Iterator<Item = usize> {
    debug_assert!(!quote.is_empty());
    let quote = quote.as_bytes();
    // KMP keeps the longest matching prefix at each fallback so dense overlaps
    // never require rescanning the source.
    let mut fallback = vec![0; quote.len()];
    let mut matched = 0;
    for index in 1..quote.len() {
        while matched > 0 && quote[index] != quote[matched] {
            matched = fallback[matched - 1];
        }
        if quote[index] == quote[matched] {
            matched += 1;
        }
        fallback[index] = matched;
    }

    let mut matched = 0;
    source.bytes().enumerate().filter_map(move |(index, byte)| {
        while matched > 0 && byte != quote[matched] {
            matched = fallback[matched - 1];
        }
        if byte == quote[matched] {
            matched += 1;
        }
        if matched == quote.len() {
            matched = fallback[matched - 1];
            // A full UTF-8 quote starts and ends on character boundaries.
            Some(index + 1 - quote.len())
        } else {
            None
        }
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Anchor {
    pub start: usize,
    pub quote: String,
    pub excerpt: String,
    prefix: String,
    suffix: String,
    occurrences: usize,
}

impl Anchor {
    pub fn new(source: &str, range: Range<usize>, excerpt: String) -> Option<Self> {
        let quote = source.get(range.clone())?;
        if quote.trim().is_empty() {
            return None;
        }
        Some(Self {
            start: range.start,
            quote: quote.into(),
            excerpt,
            occurrences: overlapping_match_starts(source, quote).count(),
            prefix: source[..range.start]
                .chars()
                .rev()
                .take(48)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect(),
            suffix: source[range.end..].chars().take(48).collect(),
        })
    }

    /// Exact quote plus surrounding context. Ambiguous or edited-away passages
    /// stay unattached, rather than silently pointing at a different occurrence.
    pub fn resolve(&self, source: &str) -> Option<Range<usize>> {
        if self.quote.is_empty() {
            return None;
        }
        let mut candidates = overlapping_match_starts(source, &self.quote)
            .map(|start| {
                let end = start + self.quote.len();
                let before = source[..start]
                    .chars()
                    .rev()
                    .zip(self.prefix.chars().rev())
                    .take_while(|(a, b)| a == b)
                    .count();
                let after = source[end..]
                    .chars()
                    .zip(self.suffix.chars())
                    .take_while(|(a, b)| a == b)
                    .count();
                (start..end, before + after)
            })
            .peekable();
        let (mut best, mut best_score) = candidates.next()?;
        if self.occurrences == 1 && candidates.peek().is_none() {
            return Some(best);
        }
        let mut tied = false;
        for (range, score) in candidates {
            if score > best_score {
                best = range;
                best_score = score;
                tied = false;
            } else if score == best_score {
                tied = true;
            }
        }
        let minimum_context =
            (self.prefix.chars().count() + self.suffix.chars().count()).clamp(1, 8);
        (best_score >= minimum_context && !tied).then_some(best)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Comment {
    pub id: u64,
    pub anchor: Anchor,
    pub body: String,
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    document: PathBuf,
    comments: Vec<Comment>,
}

pub struct Comments {
    pub entries: Vec<Comment>,
    path: Option<PathBuf>,
    document: Option<PathBuf>,
    baseline: Option<Vec<u8>>,
    pub error: Option<String>,
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

impl Comments {
    pub fn load(document: Option<&Path>) -> Self {
        match crate::preferences::data_directory() {
            Ok(root) => Self::load_in(document, &root.join("comments")),
            Err(error) => Self {
                entries: vec![],
                path: None,
                document: document.map(PathBuf::from),
                baseline: None,
                error: Some(error.to_string()),
            },
        }
    }

    fn load_in(document: Option<&Path>, root: &Path) -> Self {
        let path = document.map(|p| {
            root.join(format!(
                "{:x}.json",
                Sha256::digest(p.as_os_str().as_encoded_bytes())
            ))
        });
        let mut store = Self {
            entries: vec![],
            path,
            document: document.map(PathBuf::from),
            baseline: None,
            error: None,
        };
        if let Some(path) = &store.path {
            let loaded = (|| -> Result<_> {
                let bytes = read_optional(path)?;
                let entries = if let Some(bytes) = &bytes {
                    let file: File = serde_json::from_slice(bytes)?;
                    if file.version != 1 || Some(&file.document) != store.document.as_ref() {
                        bail!("Unsupported comment file");
                    }
                    file.comments
                } else {
                    vec![]
                };
                Ok((bytes, entries))
            })();
            match loaded {
                Ok((bytes, entries)) => {
                    store.baseline = bytes;
                    store.entries = entries;
                }
                Err(error) => store.error = Some(format!("Cannot load comments: {error}")),
            }
        }
        store
    }

    pub fn commit(&mut self, entries: Vec<Comment>) -> Result<()> {
        if let Some(error) = &self.error {
            bail!("{error}");
        }
        if let Some(path) = &self.path {
            if read_optional(path)? != self.baseline {
                bail!(
                    "Comments changed in another window. Reopen the document before adding more; your draft is kept."
                );
            }
            let bytes = serde_json::to_vec_pretty(&File {
                version: 1,
                document: self.document.clone().unwrap(),
                comments: entries.clone(),
            })?;
            fs::create_dir_all(path.parent().unwrap())?;
            crate::document::atomic_write(path, &bytes, self.baseline.is_some())?;
            self.baseline = Some(bytes);
        }
        self.entries = entries;
        Ok(())
    }

    pub fn copy_to(&mut self, document: &Path) -> Result<()> {
        if self.document.as_deref() == Some(document) {
            return Ok(());
        }
        let mut destination = Self::load(Some(document));
        if !destination.entries.is_empty() {
            bail!("Destination already has comments; existing comments were kept in this window.");
        }
        if !self.entries.is_empty() {
            destination.commit(self.entries.clone())?;
        }
        *self = destination;
        Ok(())
    }

    pub fn unsaved(&self) -> bool {
        !self.entries.is_empty() && self.path.is_none()
    }

    pub fn export(&self, title: &str, source: &str) -> String {
        let document = self
            .document
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| title.into());
        let mut out = format!("# Comments on {document}\n\n");
        for (index, comment) in self.entries.iter().enumerate() {
            let location = comment
                .anchor
                .resolve(source)
                .map(|range| {
                    let start = source[..range.start]
                        .bytes()
                        .filter(|b| *b == b'\n')
                        .count()
                        + 1;
                    let end = source[..range.end]
                        .trim_end_matches('\n')
                        .bytes()
                        .filter(|b| *b == b'\n')
                        .count()
                        + 1;
                    if start == end {
                        format!("line {start}")
                    } else {
                        format!("lines {start}–{end}")
                    }
                })
                .unwrap_or_else(|| "passage changed or removed".into());
            out.push_str(&format!("## {}. {}\n\n", index + 1, location));
            for line in comment.anchor.excerpt.lines() {
                out.push_str(&format!("> {line}\n"));
            }
            out.push_str(&format!("\n{}\n\n", comment.body));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn anchors_resolve_each_overlapping_quote_in_place() {
        let first = Anchor::new("banana", 1..4, "ana".into()).unwrap();
        let second = Anchor::new("banana", 3..6, "ana".into()).unwrap();
        assert_eq!(first.resolve("banana"), Some(1..4));
        assert_eq!(second.resolve("banana"), Some(3..6));
        assert_eq!(first.resolve("ana"), None);
        assert_eq!(second.resolve("ana"), None);

        let legacy = Anchor {
            occurrences: 1,
            ..second
        };
        assert_eq!(legacy.resolve("banana"), Some(3..6));
    }

    #[test]
    fn anchors_follow_insertions_before_overlapping_unicode_quotes() {
        let text = "ééé";
        let introduction = "# New introduction\n";
        let changed = format!("{introduction}{text}");
        for range in [0..4, 2..6] {
            let anchor = Anchor::new(text, range.clone(), "éé".into()).unwrap();
            assert_eq!(anchor.resolve(text), Some(range.clone()));
            let offset = introduction.len();
            assert_eq!(
                anchor.resolve(&changed),
                Some(range.start + offset..range.end + offset)
            );
        }
    }

    #[test]
    fn anchors_leave_equally_scored_overlapping_quotes_unattached() {
        let text = "a".repeat(99);
        let anchor = Anchor::new(&text, 48..51, "aaa".into()).unwrap();
        assert_eq!(anchor.resolve(&text), Some(48..51));
        // The insertion gives two overlapping matches 48 context characters on each side.
        assert_eq!(anchor.resolve(&format!("a{text}")), None);
    }

    #[test]
    fn anchors_follow_insertions_and_disambiguate_repeated_unicode() {
        let text = "First café.\n\nSecond café.";
        let start = text.rfind("café").unwrap();
        let anchor = Anchor::new(text, start..start + 5, "café".into()).unwrap();
        let changed = format!("# New introduction\n{text}");
        assert_eq!(
            anchor.resolve(&changed).unwrap().start,
            changed.rfind("café").unwrap()
        );
        assert!(anchor.resolve("No matching words").is_none());
        assert!(anchor.resolve("café café").is_none());
    }
    #[test]
    fn persists_privately_and_refuses_lost_updates() {
        let dir = tempfile::tempdir().unwrap();
        let doc = dir.path().join("note.md");
        let root = dir.path().join("app-data");
        let mut a = Comments::load_in(Some(&doc), &root);
        let mut b = Comments::load_in(Some(&doc), &root);
        let entry = Comment {
            id: 1,
            anchor: Anchor::new("Hello", 0..5, "Hello".into()).unwrap(),
            body: "Clarify this".into(),
        };
        a.commit(vec![entry.clone()]).unwrap();
        assert!(b.commit(vec![entry]).is_err());
        assert_eq!(
            Comments::load_in(Some(&doc), &root).entries[0].body,
            "Clarify this"
        );
        assert!(!doc.exists());
        let export = a.export("note.md", "Hello");
        assert!(export.contains("line 1\n\n> Hello\n\nClarify this"));
        let previous = a.entries.clone();
        a.commit(vec![]).unwrap();
        assert!(Comments::load_in(Some(&doc), &root).entries.is_empty());
        a.commit(previous).unwrap();
        assert_eq!(Comments::load_in(Some(&doc), &root).entries.len(), 1);
    }
    #[test]
    fn corrupt_comment_files_are_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let doc = dir.path().join("note.md");
        let store = Comments::load_in(Some(&doc), dir.path());
        let path = store.path.unwrap();
        fs::write(&path, "bad json").unwrap();
        let mut store = Comments::load_in(Some(&doc), dir.path());
        assert!(store.commit(vec![]).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "bad json");
    }
}
