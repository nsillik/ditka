# gpui-rich

The `gpui-rich` source is from the published `0.1.0-pre.3` crate (upstream revision `1e1c44b6ddc513fa5f629d14cf5dcb75305565bc`), licensed `Apache-2.0 OR MIT` as declared in its manifest.

Source: https://crates.io/crates/gpui-rich/0.1.0-pre.3

This copy is redistributed under the Apache-2.0 option; the standard license text is included in `gpui-rich/LICENSE-APACHE`. The published archive contains no separate license or NOTICE file.

It is kept locally because that release depends on GPUI Kit 0.10. Ditka uses 0.12. Compatibility changes:

- Pin GPUI Kit 0.12 in the manifest.
- Remove two explicit `IntoElement` implementations, now provided by GPUI's blanket implementation.
- Omit upstream examples/tests from the package and their manifest entries.

Ditka uses the source-backed document model only: Markdown is the authoritative text, and formatting is a display projection. Rich document serialization and automatic formatting rules are not used.
