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
            occurrences: source.matches(quote).count(),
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
        let candidates: Vec<_> = source
            .match_indices(&self.quote)
            .map(|(start, _)| {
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
            .collect();
        let minimum_context =
            (self.prefix.chars().count() + self.suffix.chars().count()).clamp(1, 8);
        if candidates.len() == 1 && (self.occurrences == 1 || candidates[0].1 >= minimum_context) {
            return Some(candidates[0].0.clone());
        }
        let best = candidates.iter().map(|(_, score)| *score).max()?;
        let mut matches = candidates.into_iter().filter(|(_, score)| *score == best);
        let first = matches.next()?;
        (best >= minimum_context && matches.next().is_none()).then_some(first.0)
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
    root: Option<PathBuf>,
    path: Option<PathBuf>,
    document: Option<PathBuf>,
    baseline: Option<Vec<u8>>,
    migration_pending: bool,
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
                error: Some(error.to_string()),
                ..Self::empty(document, None)
            },
        }
    }

    fn empty(document: Option<&Path>, root: Option<PathBuf>) -> Self {
        let path = document.zip(root.as_ref()).map(|(document, root)| {
            root.join(format!(
                "{:x}.json",
                Sha256::digest(document.as_os_str().as_encoded_bytes())
            ))
        });
        Self {
            entries: vec![],
            root,
            path,
            document: document.map(PathBuf::from),
            baseline: None,
            migration_pending: false,
            error: None,
        }
    }

    pub fn load_in(document: Option<&Path>, root: &Path) -> Self {
        let mut store = Self::empty(document, Some(root.to_path_buf()));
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

    fn copy_destination(&self, document: &Path) -> Result<Self> {
        let destination = match &self.root {
            Some(root) => Self::load_in(Some(document), root),
            None => Self::load(Some(document)),
        };
        if !destination.entries.is_empty() {
            bail!("Destination already has comments. Choose a different name.");
        }
        if !self.entries.is_empty()
            && let Some(error) = &destination.error
        {
            bail!("{error}");
        }
        Ok(destination)
    }

    pub fn preflight_copy_to(&self, document: &Path) -> Result<()> {
        if self.document.as_deref() == Some(document) && !self.migration_pending {
            return Ok(());
        }
        self.copy_destination(document).map(|_| ())
    }

    /// Bind to the saved document, retaining a write-blocked copy on failure.
    pub fn copy_to(&mut self, document: &Path) -> Result<()> {
        if self.document.as_deref() == Some(document) && !self.migration_pending {
            return Ok(());
        }
        let result = (|| -> Result<Self> {
            // Recheck after writing Markdown and commit against the destination baseline.
            let mut destination = self.copy_destination(document)?;
            if !self.entries.is_empty() {
                destination.commit(self.entries.clone())?;
            }
            Ok(destination)
        })();
        match result {
            Ok(destination) => {
                *self = destination;
                Ok(())
            }
            Err(error) => {
                self.document = Some(document.to_path_buf());
                self.path = None;
                self.baseline = None;
                self.migration_pending = true;
                let message = format!(
                    "Comments are kept in this window. Save to retry or use Save As with a different name. {error:#}"
                );
                self.error = Some(message.clone());
                bail!("{message}");
            }
        }
    }

    pub fn migration_pending(&self) -> bool {
        self.migration_pending
    }

    pub fn unsaved(&self) -> bool {
        self.migration_pending || (!self.entries.is_empty() && self.document.is_none())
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

    #[test]
    fn copy_to_detaches_when_destination_gets_comments_after_preflight() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("comments");
        let a = dir.path().join("a.md");
        let b = dir.path().join("b.md");
        let c = dir.path().join("c.md");
        let entry = Comment {
            id: 1,
            anchor: Anchor::new("Hello", 0..5, "Hello".into()).unwrap(),
            body: "Original comment".into(),
        };
        let mut source = Comments::load_in(Some(&a), &root);
        source.commit(vec![entry.clone()]).unwrap();
        let source_path = source.path.clone().unwrap();
        let original = fs::read(&source_path).unwrap();
        let mut destination = Comments::load_in(Some(&b), &root);
        destination.commit(vec![]).unwrap();
        source.preflight_copy_to(&b).unwrap();
        destination
            .commit(vec![Comment {
                body: "Destination comment".into(),
                ..entry
            }])
            .unwrap();
        let destination_path = destination.path.unwrap();
        let occupied = fs::read(&destination_path).unwrap();

        assert!(source.copy_to(&b).is_err());
        assert!(source.path.is_none());
        assert!(source.unsaved());
        assert!(source.commit(vec![]).is_err());
        assert!(source.copy_to(&b).is_err());
        assert_eq!(source.entries[0].body, "Original comment");
        assert!(
            source
                .export("Test", "Hello")
                .starts_with(&format!("# Comments on {}\n", b.display()))
        );

        source.preflight_copy_to(&c).unwrap();
        source.copy_to(&c).unwrap();
        assert!(!source.unsaved());
        assert_eq!(
            Comments::load_in(Some(&c), &root).entries[0].body,
            "Original comment"
        );
        assert_eq!(fs::read(source_path).unwrap(), original);
        assert_eq!(fs::read(destination_path).unwrap(), occupied);
    }

    #[test]
    fn empty_source_can_change_paths_with_unavailable_comment_storage() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("not-a-directory");
        fs::write(&root, "regular file").unwrap();
        let doc = dir.path().join("note.md");
        let mut comments = Comments::load_in(None, &root);
        comments.preflight_copy_to(&doc).unwrap();
        comments.copy_to(&doc).unwrap();
        assert!(!comments.unsaved());
        assert!(comments.commit(vec![]).is_err());
        assert_eq!(fs::read_to_string(root).unwrap(), "regular file");
    }
}
