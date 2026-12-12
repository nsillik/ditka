// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

//! Private, per-document annotations. Markdown files are never modified here.
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, TryLockError},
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
            fs::create_dir_all(path.parent().unwrap())?;
            // Atomic replacement changes the JSON file's identity. Keep a sibling
            // file in place so all writers lock the same file across commits.
            let lock = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(path.with_extension("lock"))
                .context("Cannot open comment lock")?;
            match lock.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => {
                    bail!(
                        "Another window is saving comments. Try again in a moment. Your draft is kept."
                    );
                }
                Err(TryLockError::Error(error)) => {
                    return Err(error).context("Cannot lock comments");
                }
            }

            let saved = (|| -> Result<_> {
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
                crate::document::atomic_write(path, &bytes, self.baseline.is_some())?;
                Ok(bytes)
            })();
            // Release even if a spawning child briefly inherited the file handle.
            let _ = lock.unlock();
            self.baseline = Some(saved?);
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
    fn held_comment_lock_allows_retry_without_changing_the_store() {
        use std::{sync::mpsc, thread, time::Duration};

        let dir = tempfile::tempdir().unwrap();
        let doc = dir.path().join("note.md");
        let mut store = Comments::load_in(Some(&doc), dir.path());
        store.commit(vec![]).unwrap();
        let path = store.path.clone().unwrap();
        let baseline = fs::read(&path).unwrap();
        let draft = Comment {
            id: 1,
            anchor: Anchor::new("Hello", 0..5, "Hello".into()).unwrap(),
            body: "Keep this draft".into(),
        };

        let held = fs::OpenOptions::new()
            .write(true)
            .open(path.with_extension("lock"))
            .unwrap();
        held.try_lock().unwrap();
        let (tx, rx) = mpsc::channel();
        let attempt = thread::scope(|scope| {
            scope.spawn(|| tx.send(store.commit(vec![draft.clone()])).unwrap());
            let attempt = rx.recv_timeout(Duration::from_secs(5));
            // Release even if a regression causes the writer to wait for the lock.
            held.unlock().unwrap();
            attempt
        });
        let error = attempt
            .expect("commit waited for the held lock")
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Another window is saving comments. Try again in a moment. Your draft is kept."
        );
        assert!(store.entries.is_empty());
        assert_eq!(fs::read(&path).unwrap(), baseline);

        store.commit(vec![draft]).unwrap();
        let saved = Comments::load_in(Some(&doc), dir.path());
        assert_eq!(saved.entries[0].body, "Keep this draft");
    }
    #[test]
    fn concurrent_processes_refuse_lost_updates() {
        use std::{
            io::{BufRead, BufReader, Read, Write},
            process::{Command, Stdio},
        };

        fn post(store: &mut Comments, body: &str) -> bool {
            let entry = Comment {
                id: 1,
                anchor: Anchor::new("Hello", 0..5, "Hello".into()).unwrap(),
                body: body.into(),
            };
            match store.commit(vec![entry]) {
                Ok(()) => true,
                Err(err) => {
                    let message = err.to_string();
                    assert!(
                        message.starts_with("Comments changed in another window.")
                            || message.starts_with("Another window is saving comments."),
                        "{message}"
                    );
                    assert!(store.entries.is_empty());
                    false
                }
            }
        }

        const CHILD_ROOT: &str = "DITKA_TEST_COMMENT_WRITER_ROOT";
        if let Some(root) = std::env::var_os(CHILD_ROOT).map(PathBuf::from) {
            let mut store = Comments::load_in(Some(&root.join("note.md")), &root);
            eprintln!("ready");
            std::io::stdin().read_exact(&mut [0]).unwrap();
            eprintln!("{}", post(&mut store, "child"));
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let doc = root.join("note.md");
        let mut store = Comments::load_in(Some(&doc), root);
        store.commit(vec![]).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "comments::tests::concurrent_processes_refuse_lost_updates",
                "--nocapture",
            ])
            .env(CHILD_ROOT, root)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = BufReader::new(child.stderr.take().unwrap());
        let mut ready = String::new();
        output.read_line(&mut ready).unwrap();
        assert_eq!(ready.trim(), "ready");
        // The child and parent both hold the baseline of the existing empty store.
        child.stdin.take().unwrap().write_all(b"!").unwrap();
        let parent_committed = post(&mut store, "parent");
        let mut result = String::new();
        output.read_to_string(&mut result).unwrap();
        assert!(child.wait().unwrap().success(), "{result}");
        let child_committed = result.trim().parse::<bool>().unwrap();

        assert_ne!(parent_committed, child_committed);
        let saved = Comments::load_in(Some(&doc), root);
        assert_eq!(saved.entries.len(), 1);
        assert_eq!(
            saved.entries[0].body,
            if parent_committed { "parent" } else { "child" }
        );
        assert!(store.path.unwrap().with_extension("lock").is_file());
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
