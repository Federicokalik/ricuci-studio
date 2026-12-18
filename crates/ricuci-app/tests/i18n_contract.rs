// SPDX-License-Identifier: AGPL-3.0-or-later

//! Contract test of the text catalogue (`docs/CONVENTIONS.md`, «Test»).
//!
//! - Every key used in `src/` is defined in `locales/it.toml`.
//! - Every key defined is used.
//! - Keys passed to `tr` and `tr_args` are string literals.
//! - The shipped fonts have a glyph for every character of every text.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use eframe::egui::{self, FontFamily, FontId};
use ricuci_app::{fonts, i18n};

/// Calls whose first argument is a key.
const CALLS: [&str; 2] = ["tr_args(", "tr("];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Keys used in `src/`, or the places where a key is not a literal.
fn used_keys() -> (BTreeSet<String>, Vec<String>) {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);

    let mut keys = BTreeSet::new();
    let mut dynamic = Vec::new();
    for file in files {
        // The module that defines `tr` is not a user of it.
        if file.file_name().is_some_and(|n| n == "i18n.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap();
        // Join lines so that `tr_args(\n    "key"` is found; skip comments.
        let code: String = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let bytes = code.as_bytes();
        let mut i = 0;
        while i < code.len() {
            // Compare bytes: `i` may sit inside a multi-byte character of a
            // comment or a string, where `code[i..]` would panic.
            let Some(call) = CALLS.iter().find(|c| bytes[i..].starts_with(c.as_bytes())) else {
                i += 1;
                continue;
            };
            let preceded_by_ident = i > 0 && {
                let b = bytes[i - 1];
                b.is_ascii_alphanumeric() || b == b'_'
            };
            let is_definition = code[..i].ends_with("fn ");
            let start = i + call.len();
            i = start;
            if preceded_by_ident || is_definition {
                continue;
            }
            let rest = code[start..].trim_start();
            if let Some(after_quote) = rest.strip_prefix('"') {
                let end = after_quote.find('"').unwrap();
                keys.insert(after_quote[..end].to_owned());
            } else {
                let line = code[..start].lines().count();
                dynamic.push(format!("{}:{line}", file.display()));
            }
        }
    }
    (keys, dynamic)
}

#[test]
fn keys_are_literals() {
    let (_, dynamic) = used_keys();
    assert!(
        dynamic.is_empty(),
        "keys that are not literals: {dynamic:?}"
    );
}

#[test]
fn used_keys_are_defined() {
    let (used, _) = used_keys();
    let defined: BTreeSet<String> = i18n::entries().map(|(k, _)| k.to_owned()).collect();
    let missing: Vec<_> = used.difference(&defined).collect();
    assert!(missing.is_empty(), "keys used but not defined: {missing:?}");
}

#[test]
fn defined_keys_are_used() {
    let (used, _) = used_keys();
    let defined: BTreeSet<String> = i18n::entries().map(|(k, _)| k.to_owned()).collect();
    let unused: Vec<_> = defined.difference(&used).collect();
    assert!(unused.is_empty(), "keys defined but not used: {unused:?}");
}

#[test]
fn fonts_cover_every_text() {
    let ctx = egui::Context::default();
    fonts::install_fonts(&ctx);
    // Fonts apply from the next pass. Nothing renders the textures here.
    let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
    output.textures_delta.clear();

    let families = [
        FontFamily::Proportional,
        FontFamily::Monospace,
        FontFamily::Name(fonts::SERIF.into()),
        FontFamily::Name(fonts::SANS_MEDIUM.into()),
        FontFamily::Name(fonts::MONO_MEDIUM.into()),
    ];
    // Guard against a check that always passes: a CJK ideograph is not shipped.
    let probe = FontId::new(13.0, FontFamily::Proportional);
    assert!(!ctx.fonts_mut(|f| f.has_glyph(&probe, '\u{6F22}')));

    let mut missing = Vec::new();
    for (key, text) in i18n::entries() {
        for c in text.chars().filter(|c| !c.is_whitespace()) {
            for family in &families {
                let font = FontId::new(13.0, family.clone());
                if !ctx.fonts_mut(|f| f.has_glyph(&font, c)) {
                    missing.push(format!("{key}: {c:?} ({family:?})"));
                }
            }
        }
    }
    assert!(
        missing.is_empty(),
        "characters without a glyph: {missing:?}"
    );
}
