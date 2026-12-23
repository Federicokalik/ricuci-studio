// SPDX-License-Identifier: AGPL-3.0-or-later

//! `cargo xtask export <dir> [--branch <name>]`: the public repository, made
//! from this one (ADR 0031). The branch is `main`; another one is for trials.
//!
//! The command clones `main` and its tags into `<dir>.next` and rewrites them
//! with `git filter-repo`:
//! - private paths leave every commit;
//! - local paths leave every file;
//! - `Co-Authored-By` lines leave every message;
//! - the personal email becomes the GitHub noreply address.
//!
//! Then it checks the result. When `<dir>` already holds an export, the new
//! one must continue it: it is fetched and fast-forwarded there, so that the
//! push needs no force. The push is the user's.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::run::{require, status};

/// The `git filter-repo` the hashes are made with (ADR 0031, point 6).
const FILTER_REPO_VERSION: &str = "a40bce548d2c";

/// Paths removed from every commit (ADR 0031, point 2). A path that ends
/// with `*` is a prefix: every path that starts with it goes.
const PRIVATE_PATHS: [&str; 15] = [
    "docs/plans/",
    "docs/ricerca/",
    "docs/ORCHESTRAZIONE.md",
    "docs/ROADMAP.md",
    "docs/ui/",
    ".claude/",
    "CLAUDE.md",
    "samples/",
    "spec/",
    ".task-spec.md",
    ".serena/",
    // Goldens decoded from the private samples (stitches of PE-DESIGN files).
    "crates/ricuci-formats/tests/golden/read/pe11/",
    "crates/ricuci-formats/tests/golden/read/write/pe11-*",
    "crates/ricuci-formats/tests/golden/write/pe11-*",
    "crates/ricuci-formats/tests/golden/normalize/pe11-*",
];

/// The private configuration, in the internal repository only (ADR 0031,
/// points 3 to 5). The words to hide cannot be written in public code.
const CONFIG: &str = ".claude/export.txt";

/// What [`CONFIG`] says.
#[derive(Debug, Default, PartialEq)]
struct Config {
    /// Lowercase words that no object of the export may contain.
    forbid: Vec<String>,
    /// `(old, new)` addresses of authors, committers and taggers.
    emails: Vec<(String, String)>,
    /// Rules of `git filter-repo --replace-text`, in order.
    replace: Vec<String>,
}

impl Config {
    fn parse(text: &str) -> Result<Self, String> {
        let mut config = Self::default();
        for (number, line) in text.lines().enumerate() {
            let line = line.trim_end();
            if line.trim().is_empty() || line.starts_with('#') {
                continue;
            }
            let (kind, rest) = line
                .split_once(' ')
                .ok_or_else(|| format!("{CONFIG}:{}: no value", number + 1))?;
            match kind {
                "forbid" => config.forbid.push(rest.trim().to_ascii_lowercase()),
                "email" => {
                    let (old, new) = rest
                        .split_once("==>")
                        .ok_or_else(|| format!("{CONFIG}:{}: email without ==>", number + 1))?;
                    config
                        .emails
                        .push((old.trim().to_owned(), new.trim().to_owned()));
                }
                "replace" => config.replace.push(rest.to_owned()),
                other => return Err(format!("{CONFIG}:{}: unknown rule `{other}`", number + 1)),
            }
        }
        if config.forbid.is_empty() || config.emails.is_empty() {
            return Err(format!("{CONFIG}: no forbidden word or no address"));
        }
        Ok(config)
    }

    fn load(root: &Path) -> Result<Self, String> {
        let path = root.join(CONFIG);
        let text = std::fs::read_to_string(&path).map_err(|err| {
            format!(
                "cannot read {}: {err}. The export runs only in the maintainer's \
                 working copy (ADR 0031)",
                path.display()
            )
        })?;
        Self::parse(&text)
    }

    /// The `--email-callback` of filter-repo.
    fn email_callback(&self) -> String {
        let mut body = String::new();
        for (old, new) in &self.emails {
            body.push_str(&format!(
                "if email.lower() == {}:\n    return {}\n",
                py_bytes(&old.to_ascii_lowercase()),
                py_bytes(new)
            ));
        }
        body.push_str("return email\n");
        body
    }

    /// Lowercase addresses that must not survive.
    fn private_emails(&self) -> Vec<String> {
        self.emails
            .iter()
            .map(|(old, _)| old.to_ascii_lowercase())
            .collect()
    }
}

/// The forbidden words of the private configuration, lowercase; none in the
/// public repository, which has no configuration.
pub fn private_words(root: &Path) -> Vec<String> {
    Config::load(root).map(|c| c.forbid).unwrap_or_default()
}

/// A Python bytes literal of `text`, for the callbacks.
fn py_bytes(text: &str) -> String {
    let mut out = String::from("b'");
    for byte in text.bytes() {
        match byte {
            b'\\' | b'\'' => {
                out.push('\\');
                out.push(char::from(byte));
            }
            0x20..=0x7e => out.push(char::from(byte)),
            _ => out.push_str(&format!("\\x{byte:02x}")),
        }
    }
    out.push('\'');
    out
}

/// Body of the `--message-callback`: drops the co-author and tool trailers,
/// then the blank lines they leave at the end.
const MESSAGE_CALLBACK: &str = "\
import re
kept = [l for l in message.split(b'\\n')
        if not l.strip().lower().startswith(b'co-authored-by:')
        and not l.strip().startswith('\\U0001F916 Generated with'.encode('utf-8'))]
out = re.sub(rb'\\n{3,}', b'\\n\\n', b'\\n'.join(kept)).rstrip()
return out + b'\\n'
";

/// `cargo xtask export <dir>`.
///
/// # Errors
///
/// A message if a tool is missing, a step fails, a check finds something
/// private, or the new export does not continue the one in `<dir>`.
pub fn run(root: &Path, args: &[String]) -> Result<(), String> {
    let (dest, branch) = match args {
        [dest] => (dest, "main"),
        [dest, flag, branch] if flag == "--branch" => (dest, branch.as_str()),
        _ => return Err("usage: cargo xtask export <dir> [--branch <name>]".into()),
    };
    let dest = PathBuf::from(dest);
    let config = Config::load(root)?;
    check_filter_repo()?;

    let next = sibling(&dest, "next")?;
    if next.exists() {
        if !next.join(".git").join("ricuci-export").exists() {
            return Err(format!(
                "{} exists and is not an export: remove it by hand",
                next.display()
            ));
        }
        std::fs::remove_dir_all(&next)
            .map_err(|err| format!("cannot remove {}: {err}", next.display()))?;
    }

    clone(root, &next, branch)?;
    rewrite(&next, &config)?;
    verify(&next, &config)?;
    let head = git_out(&next, &["rev-parse", "HEAD"])?;
    println!("export: {} at {}", next.display(), head.trim());

    if dest.exists() {
        advance(&dest, &next)?;
        std::fs::remove_dir_all(&next)
            .map_err(|err| format!("cannot remove {}: {err}", next.display()))?;
    } else {
        std::fs::rename(&next, &dest).map_err(|err| {
            format!(
                "cannot rename {} to {}: {err}",
                next.display(),
                dest.display()
            )
        })?;
    }
    let head = git_out(&dest, &["rev-parse", "HEAD"])?;
    let tags = git_out(&dest, &["tag", "--list"])?;
    println!("export: ok, {} at {}", dest.display(), head.trim());
    if !tags.trim().is_empty() {
        println!(
            "export: tags {}",
            tags.split_whitespace().collect::<Vec<_>>().join(" ")
        );
    }
    println!(
        "export: push (the user): git -C \"{}\" push origin main --follow-tags",
        dest.display()
    );
    Ok(())
}

fn check_filter_repo() -> Result<(), String> {
    require(
        "git",
        &["filter-repo", "--version"],
        "pip install git-filter-repo (https://github.com/newren/git-filter-repo)",
    )?;
    let version = Command::new("git")
        .args(["filter-repo", "--version"])
        .output()
        .map_err(|err| format!("cannot run git filter-repo: {err}"))?;
    let version = String::from_utf8_lossy(&version.stdout).trim().to_owned();
    if version == FILTER_REPO_VERSION {
        Ok(())
    } else {
        Err(format!(
            "git filter-repo {version}: the export needs {FILTER_REPO_VERSION} (ADR 0031), \
             or the hashes change"
        ))
    }
}

/// `<dir>.<suffix>` next to `dir`.
fn sibling(dir: &Path, suffix: &str) -> Result<PathBuf, String> {
    let name = dir
        .file_name()
        .ok_or_else(|| format!("{} has no folder name", dir.display()))?;
    let mut name = name.to_os_string();
    name.push(".");
    name.push(suffix);
    Ok(dir.with_file_name(name))
}

fn clone(root: &Path, next: &Path, branch: &str) -> Result<(), String> {
    let mut command = Command::new("git");
    command
        .args([
            "clone",
            "--quiet",
            "--no-local",
            "--single-branch",
            "--branch",
            branch,
        ])
        .arg(root)
        .arg(next);
    status(command, root)?;
    std::fs::write(next.join(".git").join("ricuci-export"), b"ADR 0031\n")
        .map_err(|err| format!("cannot mark {}: {err}", next.display()))
}

fn rewrite(next: &Path, config: &Config) -> Result<(), String> {
    let rules = next.join(".git").join("ricuci-export-replace.txt");
    let text: String = config.replace.iter().map(|r| format!("{r}\n")).collect();
    std::fs::write(&rules, text)
        .map_err(|err| format!("cannot write {}: {err}", rules.display()))?;
    let mut command = Command::new("git");
    command.args(["filter-repo", "--quiet", "--invert-paths"]);
    for path in PRIVATE_PATHS {
        if path.ends_with('*') {
            command.args(["--path-glob", path]);
        } else {
            command.args(["--path", path]);
        }
    }
    command
        .arg("--replace-text")
        .arg(&rules)
        .args(["--message-callback", MESSAGE_CALLBACK])
        .arg("--email-callback")
        .arg(config.email_callback());
    let result = status(command, next);
    // The rules and the commit map hold private text: they leave the clone.
    let _ = std::fs::remove_file(&rules);
    let _ = std::fs::remove_dir_all(next.join(".git").join("filter-repo"));
    result?;
    // filter-repo prunes the old objects; this makes sure no copy is left.
    let mut command = Command::new("git");
    command.args(["gc", "--quiet", "--prune=now"]);
    status(command, next)
}

/// Whether `name` is under one of [`PRIVATE_PATHS`].
fn is_private(name: &str) -> Option<&'static str> {
    PRIVATE_PATHS.iter().copied().find(|p| {
        if let Some(prefix) = p.strip_suffix('*') {
            name.starts_with(prefix)
        } else if p.ends_with('/') {
            name.starts_with(p)
        } else {
            name == *p
                || name
                    .strip_prefix(p)
                    .is_some_and(|rest| rest.starts_with('/'))
        }
    })
}

/// The checks of ADR 0031, point 5, on every object of the export.
fn verify(next: &Path, config: &Config) -> Result<(), String> {
    let messages = git_out(next, &["log", "--all", "--format=%B"])?;
    if messages.to_ascii_lowercase().contains("co-authored-by:") {
        return Err("a commit message still has a Co-Authored-By line".into());
    }
    let tag_messages = git_out(next, &["for-each-ref", "refs/tags", "--format=%(contents)"])?;
    if tag_messages
        .to_ascii_lowercase()
        .contains("co-authored-by:")
    {
        return Err("a tag message still has a Co-Authored-By line".into());
    }

    let names = git_out(next, &["log", "--all", "--name-only", "--format="])?;
    for name in names.lines().filter(|l| !l.is_empty()) {
        if let Some(private) = is_private(name) {
            return Err(format!(
                "private path {private} still in the history: {name}"
            ));
        }
    }

    let people = git_out(next, &["log", "--all", "--format=%an <%ae>%n%cn <%ce>"])?;
    let private = config.private_emails();
    for person in people.lines().filter(|l| !l.is_empty()) {
        let lower = person.to_ascii_lowercase();
        if private.iter().any(|email| lower.contains(email.as_str())) {
            return Err("a private address is still in the history".into());
        }
    }

    let found = scan_objects(next, &config.forbid)?;
    if let Some((id, word)) = found {
        // The word itself is private: only its position in the list is shown.
        let index = config.forbid.iter().position(|w| *w == word).unwrap_or(0) + 1;
        return Err(format!(
            "object {id} contains forbidden word {index} of {CONFIG}"
        ));
    }
    Ok(())
}

/// The first object that contains a forbidden string, with the string.
fn scan_objects(next: &Path, forbidden: &[String]) -> Result<Option<(String, String)>, String> {
    let mut child = Command::new("git")
        .args(["cat-file", "--batch-all-objects", "--batch"])
        .current_dir(next)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|err| format!("cannot run git cat-file: {err}"))?;
    let stdout = child.stdout.take().ok_or("git cat-file has no output")?;
    let mut reader = BufReader::new(stdout);
    let mut header = String::new();
    let mut found = None;
    loop {
        header.clear();
        let read = reader
            .read_line(&mut header)
            .map_err(|err| format!("cannot read git cat-file: {err}"))?;
        if read == 0 {
            break;
        }
        let mut parts = header.split_whitespace();
        let id = parts.next().unwrap_or_default().to_owned();
        let size: usize = parts
            .nth(1)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| format!("bad git cat-file header: {header}"))?;
        let mut body = vec![0; size + 1];
        reader
            .read_exact(&mut body)
            .map_err(|err| format!("cannot read object {id}: {err}"))?;
        if found.is_none() {
            body.make_ascii_lowercase();
            if let Some(word) = forbidden.iter().find(|w| contains(&body, w.as_bytes())) {
                found = Some((id, word.clone()));
            }
        }
    }
    let exit = child.wait().map_err(|err| format!("git cat-file: {err}"))?;
    if !exit.success() {
        return Err(format!("git cat-file failed ({exit})"));
    }
    Ok(found)
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

/// Fast-forwards the export in `dest` to the one in `next`.
fn advance(dest: &Path, next: &Path) -> Result<(), String> {
    if !dest.join(".git").exists() {
        return Err(format!(
            "{} exists and is not a git repository",
            dest.display()
        ));
    }
    let dirty = git_out(dest, &["status", "--porcelain"])?;
    if !dirty.trim().is_empty() {
        return Err(format!("{} has local changes", dest.display()));
    }
    let current = git_out(dest, &["branch", "--show-current"])?;
    let wanted = git_out(next, &["branch", "--show-current"])?;
    if current.trim() != wanted.trim() {
        return Err(format!("{} is not on {}", dest.display(), wanted.trim()));
    }
    let mut command = Command::new("git");
    command
        .args(["fetch", "--quiet", "--no-tags"])
        .arg(next)
        .arg(wanted.trim());
    status(command, dest)?;
    let mut command = Command::new("git");
    command.args(["merge", "--quiet", "--ff-only", "FETCH_HEAD"]);
    status(command, dest).map_err(|err| {
        format!("the new export does not continue the old one (ADR 0031, point 6): {err}")
    })?;
    // A tag that already exists with another target makes the fetch fail.
    let mut command = Command::new("git");
    command
        .args(["fetch", "--quiet"])
        .arg(next)
        .arg("refs/tags/*:refs/tags/*");
    status(command, dest)
}

fn git_out(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|err| format!("cannot run git {}: {err}", args.join(" ")))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_words_inside_bytes() {
        assert!(contains(b"a path c:\\users\\someone\\x", b"someone"));
        assert!(!contains(b"nothing here", b"someone"));
    }

    #[test]
    fn the_config_reads_its_rules() {
        let text = "# comment\n\nforbid SomeOne\nemail A@Example.org==>b@example.org\nreplace literal:x==>y\n";
        let config = Config::parse(text).expect("config");
        assert_eq!(config.forbid, ["someone"]);
        assert_eq!(
            config.emails,
            [("A@Example.org".to_owned(), "b@example.org".to_owned())]
        );
        assert_eq!(config.replace, ["literal:x==>y"]);
        assert!(config.email_callback().contains("b'a@example.org'"));
        assert!(Config::parse("forbid x\n").is_err());
        assert!(Config::parse("forbid x\nemail a==>b\nwhat y\n").is_err());
    }

    #[test]
    fn python_bytes_are_escaped() {
        assert_eq!(py_bytes("a'b\\c"), "b'a\\'b\\\\c'");
        assert_eq!(py_bytes("è"), "b'\\xc3\\xa8'");
    }

    #[test]
    fn private_paths_cover_the_internal_files_and_goldens() {
        for path in [
            "CLAUDE.md",
            ".claude/export.txt",
            "docs/plans/A1-alpha.md",
            "samples/pe11/x.pes",
            "spec/x.md",
            "crates/ricuci-formats/tests/golden/write/pe11-10-rect-fill.pes.dst",
            "crates/ricuci-formats/tests/golden/read/pe11/10-rect-fill.pes.txt",
        ] {
            assert!(is_private(path).is_some(), "{path}");
        }
        for path in [
            "README.md",
            "crates/ricuci-formats/tests/golden/write/ts-lobster.pes.dst",
            "docs/ROADMAP.mdx",
        ] {
            assert!(is_private(path).is_none(), "{path}");
        }
    }

    #[test]
    fn sibling_adds_a_suffix() {
        let next = sibling(Path::new("C:/dev/public"), "next").expect("name");
        assert_eq!(next, Path::new("C:/dev/public.next"));
    }

    #[test]
    fn this_file_holds_no_private_word() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let Ok(config) = Config::load(&root) else {
            return; // The public repository has no private configuration.
        };
        let text = include_str!("export.rs").to_ascii_lowercase();
        for word in &config.forbid {
            assert!(!text.contains(word.as_str()), "forbidden word in export.rs");
        }
    }
}
