// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

use crate::cli::Appearance;
use anyhow::{Context, Result};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn load(path: &Path) -> Result<Appearance> {
    let Some(settings) = read(path)? else {
        return Ok(Appearance::System);
    };
    Ok(settings
        .get("appearance")
        .cloned()
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default())
}

fn read(path: &Path) -> Result<Option<serde_json::Value>> {
    match fs::read(path) {
        Ok(bytes) => {
            let value: serde_json::Value = serde_json::from_slice(&bytes)?;
            anyhow::ensure!(value.is_object(), "Settings must be a JSON object");
            Ok(Some(value))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub fn save(path: &Path, appearance: Appearance) -> Result<()> {
    // Preserve any other settings, and never overwrite an unreadable file.
    let previous = read(path)?;
    let replace = previous.is_some();
    let mut settings = previous.unwrap_or_else(|| serde_json::json!({}));
    settings["appearance"] = serde_json::to_value(appearance)?;
    fs::create_dir_all(path.parent().context("Missing settings directory")?)?;
    crate::document::atomic_write(path, &serde_json::to_vec_pretty(&settings)?, replace)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saves_appearance_without_losing_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        assert_eq!(load(&path).unwrap(), Appearance::System);
        fs::write(&path, r#"{"other":42}"#).unwrap();
        save(&path, Appearance::Dark).unwrap();
        assert_eq!(load(&path).unwrap(), Appearance::Dark);
        assert_eq!(read(&path).unwrap().unwrap()["other"], 42);
        fs::write(&path, "invalid").unwrap();
        assert!(save(&path, Appearance::Light).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "invalid");
    }
}

pub fn data_directory() -> Result<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        return Ok(
            PathBuf::from(std::env::var_os("HOME").context("No home directory")?)
                .join("Library/Application Support/Ditka"),
        );
    }
    #[cfg(target_os = "windows")]
    {
        return Ok(PathBuf::from(
            std::env::var_os("APPDATA").context("No application data directory")?,
        )
        .join("Ditka"));
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Ok(std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .context("No application data directory")?
            .join("ditka"))
    }
}
