// SPDX-License-Identifier: AGPL-3.0-or-later

//! `cargo xtask fonts-catalog`: the shipped list of Google Fonts
//! (ADR 0021, point 2), `crates/ricuci-text/catalog/google-fonts.tsv`.
//!
//! Reads a partial clone of `google/fonts` at a fixed commit, in
//! `target/fonts-src/google-fonts/`: trees and `ofl/*/METADATA.pb` only, no
//! font file (`--filter=blob:none`, sparse checkout). One line per family
//! with the `latin` subset: family, category, licence, path under `ofl/`,
//! git blob SHA-1 of the regular font (weight 400, normal style, or the
//! closest weight). The app checks a downloaded file against that SHA-1.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::run::{require, status};

const URL: &str = "https://github.com/google/fonts.git";

/// Must match `ricuci_text::catalog::GOOGLE_FONTS_COMMIT`.
const COMMIT: &str = "ba5b6e57f9ba58c967fbe54dafb5eaa12fcc77c9";

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|err| format!("cannot run git: {err}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The partial clone at [`COMMIT`], made if missing.
fn ensure(root: &Path) -> Result<PathBuf, String> {
    require("git", &["--version"], "https://git-scm.com/downloads")?;
    let dir = root.join("target").join("fonts-src").join("google-fonts");
    if !dir.join(".git").exists() {
        std::fs::create_dir_all(&dir)
            .map_err(|err| format!("cannot create {}: {err}", dir.display()))?;
        for args in [
            &["init", "--quiet"][..],
            &["config", "core.autocrlf", "false"],
            &["remote", "add", "origin", URL],
            &["sparse-checkout", "set", "--no-cone", "/ofl/*/METADATA.pb"],
        ] {
            let mut cmd = Command::new("git");
            cmd.args(args);
            status(cmd, &dir)?;
        }
    }
    let head = git(&dir, &["rev-parse", "HEAD"]).unwrap_or_default();
    if head.trim() != COMMIT {
        let mut fetch = Command::new("git");
        fetch.args([
            "fetch",
            "--quiet",
            "--depth",
            "1",
            "--filter=blob:none",
            "origin",
            COMMIT,
        ]);
        status(fetch, &dir)?;
        let mut checkout = Command::new("git");
        checkout.args(["checkout", "--quiet", "--detach", COMMIT]);
        status(checkout, &dir)?;
        git(
            &dir,
            &["sparse-checkout", "set", "--no-cone", "/ofl/*/METADATA.pb"],
        )?;
    }
    Ok(dir)
}

/// The fields of a `METADATA.pb` (text protobuf) that the list needs.
#[derive(Debug, Default)]
struct Metadata {
    name: String,
    category: String,
    license: String,
    latin: bool,
    /// (style, weight, file name).
    fonts: Vec<(String, u32, String)>,
}

fn unquote(value: &str) -> String {
    value.trim().trim_matches('"').to_owned()
}

fn parse_metadata(text: &str) -> Metadata {
    let mut meta = Metadata::default();
    let mut depth = 0usize;
    let mut font: Option<(String, u32, String)> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.ends_with('{') {
            if depth == 0 && line.starts_with("fonts") {
                font = Some((String::new(), 0, String::new()));
            }
            depth += 1;
            continue;
        }
        if line == "}" {
            depth = depth.saturating_sub(1);
            if depth == 0
                && let Some(f) = font.take()
            {
                meta.fonts.push(f);
            }
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        match (depth, key.trim()) {
            (0, "name") => meta.name = unquote(value),
            (0, "category") if meta.category.is_empty() => meta.category = unquote(value),
            (0, "license") => meta.license = unquote(value),
            (0, "subsets") => meta.latin |= unquote(value) == "latin",
            (1, "style") => {
                if let Some(f) = font.as_mut() {
                    f.0 = unquote(value);
                }
            }
            (1, "weight") => {
                if let Some(f) = font.as_mut() {
                    f.1 = value.trim().parse().unwrap_or(0);
                }
            }
            (1, "filename") => {
                if let Some(f) = font.as_mut() {
                    f.2 = unquote(value);
                }
            }
            _ => {}
        }
    }
    meta
}

/// Our category id, or `None` for a category the app does not show.
fn category(google: &str) -> Option<&'static str> {
    match google {
        "SANS_SERIF" => Some("sans"),
        "SERIF" => Some("serif"),
        "HANDWRITING" => Some("handwriting"),
        "DISPLAY" => Some("display"),
        "MONOSPACE" => Some("monospace"),
        _ => None,
    }
}

/// The regular font of a family: normal style, weight closest to 400 (the
/// lighter one on a tie), then the file name.
fn regular(fonts: &[(String, u32, String)]) -> Option<&str> {
    fonts
        .iter()
        .filter(|(style, _, file)| style == "normal" && file.ends_with(".ttf"))
        .min_by_key(|(_, weight, file)| (weight.abs_diff(400), *weight, file.clone()))
        .map(|(_, _, file)| file.as_str())
}

/// `cargo xtask fonts-catalog`.
///
/// # Errors
///
/// A message if git fails or the output cannot be written.
pub fn run(root: &Path) -> Result<(), String> {
    let dir = ensure(root)?;
    let mut families: Vec<String> = std::fs::read_dir(dir.join("ofl"))
        .map_err(|err| format!("cannot read ofl/: {err}"))?
        .filter_map(Result::ok)
        .filter(|e| e.path().join("METADATA.pb").exists())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    families.sort();

    // Blob ids of every file under ofl/, from the trees only.
    let tree = git(&dir, &["ls-tree", "-r", COMMIT, "--", "ofl"])?;
    let mut blobs = std::collections::BTreeMap::new();
    for line in tree.lines() {
        // "<mode> blob <sha>\t<path>"
        let Some((head, path)) = line.split_once('\t') else {
            continue;
        };
        if let Some(sha) = head.split_whitespace().nth(2) {
            blobs.insert(path.to_owned(), sha.to_owned());
        }
    }

    let mut out = String::new();
    let mut skipped = 0usize;
    for family_dir in &families {
        let text = std::fs::read_to_string(dir.join("ofl").join(family_dir).join("METADATA.pb"))
            .map_err(|err| format!("cannot read {family_dir}/METADATA.pb: {err}"))?;
        let meta = parse_metadata(&text);
        let line = (|| {
            if !meta.latin || meta.license != "OFL" || meta.name.contains('\t') {
                return None;
            }
            let cat = category(&meta.category)?;
            let file = regular(&meta.fonts)?;
            let path = format!("{family_dir}/{file}");
            let sha = blobs.get(&format!("ofl/{path}"))?;
            Some(format!("{}\t{cat}\tOFL-1.1\t{path}\t{sha}\n", meta.name))
        })();
        match line {
            Some(l) => out.push_str(&l),
            None => skipped += 1,
        }
    }
    let target = root
        .join("crates")
        .join("ricuci-text")
        .join("catalog")
        .join("google-fonts.tsv");
    std::fs::write(&target, &out)
        .map_err(|err| format!("cannot write {}: {err}", target.display()))?;
    let mut summary = String::new();
    let _ = write!(
        summary,
        "fonts-catalog: {} families, {skipped} skipped, at {COMMIT}",
        out.lines().count()
    );
    println!("{summary}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_fields_the_list_needs() {
        let meta = parse_metadata(
            "name: \"Caveat\"\nlicense: \"OFL\"\ncategory: \"HANDWRITING\"\nfonts {\n  name: \"Caveat\"\n  style: \"normal\"\n  weight: 400\n  filename: \"Caveat[wght].ttf\"\n}\nsubsets: \"latin\"\naxes {\n  tag: \"wght\"\n}\n",
        );
        assert_eq!(meta.name, "Caveat");
        assert_eq!(meta.category, "HANDWRITING");
        assert!(meta.latin);
        assert_eq!(regular(&meta.fonts), Some("Caveat[wght].ttf"));
    }

    #[test]
    fn regular_prefers_400_then_lighter() {
        let fonts = vec![
            ("normal".to_owned(), 700, "B.ttf".to_owned()),
            ("italic".to_owned(), 400, "I.ttf".to_owned()),
            ("normal".to_owned(), 300, "L.ttf".to_owned()),
            ("normal".to_owned(), 500, "M.ttf".to_owned()),
        ];
        assert_eq!(regular(&fonts), Some("L.ttf"));
    }
}
