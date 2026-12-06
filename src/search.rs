// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Ditka contributors

use std::ops::Range;

/// Literal, Unicode-aware, case-insensitive matching with original byte offsets.
pub fn matches(text: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let Ok(pattern) = regex::RegexBuilder::new(&regex::escape(query))
        .case_insensitive(true)
        .build()
    else {
        return Vec::new();
    };
    pattern.find_iter(text).map(|m| m.range()).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn unicode_offsets_and_literal_metacharacters() {
        let text = "🦀 Élan [x] élan";
        let ranges = super::matches(text, "élan");
        assert_eq!(
            ranges.iter().map(|r| &text[r.clone()]).collect::<Vec<_>>(),
            ["Élan", "élan"]
        );
        assert_eq!(super::matches(text, "[x]"), vec![11..14]);
        assert!(super::matches(text, "").is_empty());
    }
}
