// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

use clap::{Parser, ValueEnum};
use std::path::PathBuf;

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    Light,
    Dark,
    #[default]
    System,
}

#[derive(Clone, Debug, Parser)]
#[command(
    version,
    about = "A quiet Markdown reader. Press i to edit, Esc to read, ? for keys.",
    after_help = "Examples:\n  ditka report.md\n  ditka --edit notes.md\n  agent | ditka - --title 'Agent report'\n  ditka report.md --readonly\n\nRuns in the foreground until all its windows close, so harnesses can wait on the process."
)]
pub struct Cli {
    /// Markdown files, one per window. Use - once to read stdin. Missing files start empty.
    pub files: Vec<PathBuf>,
    /// Start in source editing mode.
    #[arg(short, long, conflicts_with = "readonly")]
    pub edit: bool,
    /// Disable editing and saving.
    #[arg(short, long)]
    pub readonly: bool,
    /// Window title, useful for piped agent output.
    #[arg(long)]
    pub title: Option<String>,
    /// Page appearance for this launch (otherwise use saved choice, or system).
    #[arg(long, value_enum)]
    pub theme: Option<Appearance>,
    /// Do not watch the file for external changes.
    #[arg(long)]
    pub no_watch: bool,
    /// Open the source editor at this line (1-based).
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..), conflicts_with = "readonly")]
    pub line: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cli_contract() {
        assert!(Cli::try_parse_from(["ditka", "--edit", "--readonly"]).is_err());
        assert!(Cli::try_parse_from(["ditka", "--line", "0"]).is_err());
        let cli = Cli::try_parse_from(["ditka", "-", "--title", "Agent result"]).unwrap();
        assert_eq!(cli.files, vec![PathBuf::from("-")]);
        assert_eq!(cli.title.as_deref(), Some("Agent result"));
        let cli = Cli::try_parse_from(["ditka", "one.md", "two.md"]).unwrap();
        assert_eq!(cli.files.len(), 2);
    }
}
