// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

use anyhow::{Context, Result, bail};
use similar::{Algorithm, DiffTag, capture_diff_slices_deadline};
use std::{
    borrow::Cow,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// The exact bytes last accepted from disk are the save conflict baseline.
/// Text in memory uses LF. Line terminators and the UTF-8 BOM are preserved on disk.
#[derive(Debug)]
pub struct Document {
    pub path: Option<PathBuf>,
    pub title: String,
    pub text: String,
    baseline_text: String,
    disk: Option<Vec<u8>>,
    crlf: bool,
    bom: bool,
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("Cannot read {}", path.display())),
    }
}

fn read_destination(path: &Path) -> Result<Option<Vec<u8>>> {
    // An existing link was resolved at open. Inspect the stored path itself
    // before reading so a replacement link cannot pass the byte comparison.
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => read_optional(path),
        Ok(_) => {
            bail!("File type changed on disk. Save As to keep your edits, or reopen the file.")
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("Cannot inspect {}", path.display())),
    }
}

fn decode(bytes: &[u8]) -> Result<(String, bool, bool)> {
    let raw = std::str::from_utf8(bytes).context("Markdown must be UTF-8")?;
    let bom = raw.starts_with('\u{feff}');
    let raw = raw.trim_start_matches('\u{feff}');
    Ok((raw.replace("\r\n", "\n"), raw.contains("\r\n"), bom))
}

impl Document {
    pub fn canonical_path(path: &Path) -> Result<PathBuf> {
        // Resolve symlinks before using atomic rename, preserving the link itself.
        if path.exists() {
            Ok(fs::canonicalize(path)?)
        } else {
            let absolute = std::path::absolute(path)?;
            let parent = fs::canonicalize(absolute.parent().context("Missing parent directory")?)?;
            Ok(parent.join(absolute.file_name().context("Missing file name")?))
        }
    }

    pub fn open(path: &Path) -> Result<Self> {
        let path = Self::canonical_path(path)?;
        let disk = read_optional(&path)?;
        let (text, crlf, bom) = decode(disk.as_deref().unwrap_or_default())?;
        let title = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        Ok(Self {
            path: Some(path),
            title,
            baseline_text: text.clone(),
            text,
            disk,
            crlf,
            bom,
        })
    }

    pub fn scratch(text: String, title: String) -> Self {
        Self {
            path: None,
            title,
            baseline_text: text.clone(),
            text,
            disk: None,
            crlf: false,
            bom: false,
        }
    }

    pub fn differs_from_saved(&self, text: &str) -> bool {
        text != self.baseline_text
    }

    pub fn dirty(&self) -> bool {
        self.text != self.baseline_text
    }

    pub fn disk_changed(&self) -> Result<bool> {
        match &self.path {
            Some(path) => Ok(read_destination(path)? != self.disk),
            None => Ok(false),
        }
    }

    /// Refuse a lost update even if the file watcher has not delivered its event.
    pub fn save(&mut self) -> Result<()> {
        let path = self
            .path
            .as_ref()
            .context("No file path — use Save As (Cmd-Shift-S)")?;
        if self.disk_changed()? {
            bail!(
                "File changed on disk. Save As to keep both versions, or reload to discard your edits."
            );
        }
        if self.disk.is_some() && !self.dirty() {
            return Ok(());
        }
        let bytes = self.encode().into_owned();
        atomic_write(path, &bytes, self.disk.is_some())?;
        self.disk = Some(bytes);
        self.baseline_text.clone_from(&self.text);
        Ok(())
    }

    fn encode(&self) -> Cow<'_, [u8]> {
        if let Some(disk) = &self.disk
            && !self.dirty()
        {
            return Cow::Borrowed(disk);
        }
        let mut bytes = Vec::with_capacity(self.text.len());
        if self.bom {
            bytes.extend_from_slice(b"\xef\xbb\xbf");
        }
        if self.crlf {
            self.encode_crlf(&mut bytes);
        } else {
            bytes.extend_from_slice(self.text.as_bytes());
        }
        Cow::Owned(bytes)
    }

    fn encode_crlf(&self, bytes: &mut Vec<u8>) {
        let lf_terminators = self
            .disk
            .as_deref()
            .unwrap_or_default()
            .split_inclusive(|&byte| byte == b'\n')
            .map(|line| line.ends_with(b"\n") && !line.ends_with(b"\r\n"));
        if !lf_terminators.clone().any(|lf| lf) {
            bytes.extend_from_slice(self.text.replace('\n', "\r\n").as_bytes());
            return;
        }

        let old_lf: Vec<_> = lf_terminators.collect();
        let old_lines: Vec<_> = self.baseline_text.split_inclusive('\n').collect();
        let new_lines: Vec<_> = self.text.split_inclusive('\n').collect();
        let mut new_lf = vec![false; new_lines.len()];
        // Preserve aligned terminators, including in one-for-one replacements.
        // A deadline lets very large rewrites fall back to approximate alignment.
        let deadline = Instant::now() + Duration::from_millis(100);
        for op in
            capture_diff_slices_deadline(Algorithm::Myers, &old_lines, &new_lines, Some(deadline))
        {
            let (tag, old, new) = op.as_tag_tuple();
            if tag == DiffTag::Equal || (tag == DiffTag::Replace && old.len() == new.len()) {
                new_lf[new].copy_from_slice(&old_lf[old]);
            }
        }
        for (line, lf) in new_lines.into_iter().zip(new_lf) {
            if let Some(body) = line.strip_suffix('\n')
                && !lf
            {
                bytes.extend_from_slice(body.as_bytes());
                bytes.extend_from_slice(b"\r\n");
            } else {
                bytes.extend_from_slice(line.as_bytes());
            }
        }
    }

    /// Save As never silently replaces an existing file.
    pub fn save_as(&mut self, path: &Path) -> Result<()> {
        self.save_as_with_preflight(path, |_| Ok(()))
    }

    /// Check related data against the resolved destination before writing Markdown.
    pub fn save_as_with_preflight(
        &mut self,
        path: &Path,
        preflight: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<()> {
        let destination = Self::open(path)?;
        if destination.disk.is_some() {
            bail!("That file already exists. Choose a new name.");
        }
        let path = destination.path.as_deref().unwrap();
        preflight(path)?;
        let bytes = self.encode();
        atomic_write(path, &bytes, false)?;
        self.disk = Some(bytes.into_owned());
        self.baseline_text.clone_from(&self.text);
        self.path = destination.path;
        self.title = destination.title;
        Ok(())
    }

    pub fn reload(&mut self) -> Result<()> {
        let path = self
            .path
            .as_ref()
            .context("This document has no file to reload")?;
        let disk =
            read_destination(path)?.context("File was removed; your buffer is still available")?;
        let (text, crlf, bom) = decode(&disk)?;
        self.baseline_text.clone_from(&text);
        self.text = text;
        self.crlf = crlf;
        self.bom = bom;
        self.disk = Some(disk);
        Ok(())
    }
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8], replace: bool) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("Missing parent")?)?;
    if replace {
        temp.as_file()
            .set_permissions(fs::metadata(path)?.permissions())?;
    }
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    if replace {
        temp.persist(path).map_err(|e| e.error)?;
    } else {
        temp.persist_noclobber(path).map_err(|e| e.error)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn save_preserves_unicode_crlf_bom_and_no_final_newline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        fs::write(&path, "\u{feff}# Hello\r\n世界").unwrap();
        let mut doc = Document::open(&path).unwrap();
        doc.text.push_str(" 🦀");
        doc.save().unwrap();
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "\u{feff}# Hello\r\n世界 🦀"
        );
        assert!(!doc.dirty());
    }

    #[test]
    fn unchanged_mixed_save_preserves_bytes_and_checks_for_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        let original = b"one\r\ntwo\nthree\n";
        fs::write(&path, original).unwrap();
        let mut doc = Document::open(&path).unwrap();
        assert_eq!(doc.text, "one\ntwo\nthree\n");
        doc.save().unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);

        let external = b"one\r\ntwo\r\nthree\n";
        fs::write(&path, external).unwrap();
        assert!(doc.save().is_err());
        assert_eq!(fs::read(&path).unwrap(), external);
    }

    #[test]
    fn mixed_save_keeps_terminators_through_insertions_deletions_and_replacements() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        fs::write(&path, "\u{feff}one\r\ntwo\nthree\r\nfour\nfive").unwrap();
        let mut doc = Document::open(&path).unwrap();
        doc.text = "inserted\none\ntwo\nfour\nfive".into();
        doc.save().unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "\u{feff}inserted\r\none\r\ntwo\nfour\nfive"
        );

        doc.text = "two\n四\nfive".into();
        doc.save().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "\u{feff}two\n四\nfive");
        assert!(!doc.dirty());
        assert!(!doc.disk_changed().unwrap());
    }

    #[test]
    fn save_as_preserves_mixed_terminators_in_unchanged_and_edited_copies() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("original.md");
        let copy = dir.path().join("copy.md");
        let edited = dir.path().join("edited.md");
        let contents = "\u{feff}one\r\ntwo\nthree";
        fs::write(&original, contents).unwrap();
        let mut doc = Document::open(&original).unwrap();
        doc.save_as(&copy).unwrap();
        assert_eq!(fs::read_to_string(&copy).unwrap(), contents);

        doc.text = "one\n二\nthree".into();
        fs::write(&copy, "external edit").unwrap();
        doc.save_as(&edited).unwrap();
        assert_eq!(
            fs::read_to_string(&edited).unwrap(),
            "\u{feff}one\r\n二\nthree"
        );
        assert_eq!(fs::read_to_string(&original).unwrap(), contents);
        assert_eq!(fs::read_to_string(&copy).unwrap(), "external edit");
        assert_eq!(doc.path, Some(fs::canonicalize(&edited).unwrap()));
        assert!(!doc.dirty());
        assert!(!doc.disk_changed().unwrap());
    }

    #[test]
    fn saves_create_empty_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.md");
        let mut doc = Document::open(&path).unwrap();
        doc.save().unwrap();
        assert!(fs::read(&path).unwrap().is_empty());

        let path = dir.path().join("scratch.md");
        let mut doc = Document::scratch(String::new(), "Untitled".into());
        doc.save_as(&path).unwrap();
        assert!(fs::read(&path).unwrap().is_empty());
    }

    #[test]
    fn refuses_external_edit_and_deletion() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        fs::write(&path, "original").unwrap();
        let mut doc = Document::open(&path).unwrap();
        doc.text = "mine".into();
        fs::write(&path, "agent").unwrap();
        assert!(doc.save().is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "agent");
        fs::remove_file(&path).unwrap();
        assert!(doc.save().is_err());
        assert!(doc.reload().is_err());
        assert_eq!(doc.text, "mine");
    }
    #[test]
    fn new_file_cannot_overwrite_a_racing_writer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.md");
        let mut doc = Document::open(&path).unwrap();
        doc.text = "mine".into();
        fs::write(&path, "agent").unwrap();
        assert!(doc.save().is_err());
    }
    #[test]
    fn save_as_keeps_both_versions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.md");
        let mut doc = Document::scratch("draft".into(), "Untitled".into());
        doc.save_as(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "draft");
        assert!(doc.save_as(&path).is_err());
        assert_eq!(doc.text, "draft");
    }
    #[test]
    fn reload_updates_baseline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        fs::write(&path, "one").unwrap();
        let mut doc = Document::open(&path).unwrap();
        fs::write(&path, "two").unwrap();
        assert!(doc.disk_changed().unwrap());
        doc.reload().unwrap();
        assert_eq!(doc.text, "two");
        assert!(!doc.disk_changed().unwrap());
        assert!(!doc.dirty());
    }
    #[test]
    fn rejects_non_utf8() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        fs::write(&path, [0xff]).unwrap();
        assert!(Document::open(&path).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn save_refuses_replacement_symlink_with_identical_bytes() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        let target = dir.path().join("target.md");
        fs::write(&path, "original").unwrap();
        fs::write(&target, "original").unwrap();
        let mut doc = Document::open(&path).unwrap();
        doc.text = "edited".into();
        fs::remove_file(&path).unwrap();
        symlink(&target, &path).unwrap();

        let error = doc.save().unwrap_err();
        assert!(error.to_string().contains("File type changed on disk"));
        assert_eq!(fs::read_link(&path).unwrap(), target);
        assert_eq!(fs::read_to_string(&target).unwrap(), "original");
        assert_eq!(doc.text, "edited");
        assert!(doc.dirty());
    }
    #[cfg(unix)]
    #[test]
    fn reload_refuses_replacement_symlink() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        let target = dir.path().join("target.md");
        fs::write(&path, "original").unwrap();
        fs::write(&target, "replacement").unwrap();
        let mut doc = Document::open(&path).unwrap();
        doc.text = "edited".into();
        fs::remove_file(&path).unwrap();
        symlink(&target, &path).unwrap();

        let error = doc.reload().unwrap_err();
        assert!(error.to_string().contains("File type changed on disk"));
        assert_eq!(doc.text, "edited");
        assert!(doc.dirty());

        fs::remove_file(&path).unwrap();
        fs::write(&path, "original").unwrap();
        assert!(!doc.disk_changed().unwrap());
    }
    #[cfg(unix)]
    #[test]
    fn save_preserves_symlink_and_permissions() {
        use std::os::unix::{fs::PermissionsExt, fs::symlink};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("note.md");
        let link = dir.path().join("link.md");
        fs::write(&path, "one").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        symlink(&path, &link).unwrap();
        let mut doc = Document::open(&link).unwrap();
        doc.text = "two".into();
        doc.save().unwrap();
        assert!(link.is_symlink());
        assert_eq!(fs::read_to_string(link).unwrap(), "two");
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
}
