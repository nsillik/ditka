// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

use anyhow::{Context, Result, bail};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

/// The exact bytes last accepted from disk are the save conflict baseline.
/// Text in memory uses LF; a file's original CRLF and UTF-8 BOM survive edits.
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
    pub fn open(path: &Path) -> Result<Self> {
        // Resolve symlinks before using atomic rename, preserving the link itself.
        let path = if path.exists() {
            fs::canonicalize(path)?
        } else {
            let absolute = std::path::absolute(path)?;
            let parent = fs::canonicalize(absolute.parent().context("Missing parent directory")?)?;
            parent.join(absolute.file_name().context("Missing file name")?)
        };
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
        let mut bytes = Vec::new();
        if self.bom {
            bytes.extend_from_slice(b"\xef\xbb\xbf");
        }
        let text = if self.crlf {
            self.text.replace('\n', "\r\n")
        } else {
            self.text.clone()
        };
        bytes.extend_from_slice(text.as_bytes());
        atomic_write(path, &bytes, self.disk.is_some())?;
        self.disk = Some(bytes);
        self.baseline_text.clone_from(&self.text);
        Ok(())
    }

    /// Save As never silently replaces an existing file.
    pub fn save_as(&mut self, path: &Path) -> Result<()> {
        let mut destination = Self::open(path)?;
        if destination.disk.is_some() {
            bail!("That file already exists. Choose a new name.");
        }
        destination.text.clone_from(&self.text);
        destination.crlf = self.crlf;
        destination.bom = self.bom;
        destination.save()?;
        *self = destination;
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
