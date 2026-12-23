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

/// Paths removed from every commit (ADR 0031, point 2).
const PRIVATE_PATHS: [&str; 11] = [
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
];

// The private strings are written in pieces, so that this file passes its own
// checks and the replacements leave it unchanged.

/// The user name of the coordinator's computer.
const USER: &str = "<utente>";
/// The local folder of the dirty room, below the home folder.
const DIRTY_ROOM: &str = "<stanza sporca>";

/// The personal address and its public replacement (ADR 0031, point 4).
const PRIVATE_EMAIL: &str = "<indirizzo personale>";
const PUBLIC_EMAIL: &str = "52151944+Federicokalik@users.noreply.github.com";

/// Text replaced in every file of every commit, in this order (ADR 0031,
/// point 3). Format of `git filter-repo --replace-text`.
fn replacements() -> String {
    let home = format!("C:\\Users\\{USER}\\{DIRTY_ROOM}");
    let paths = [
        (
            format!("{home}\\re\\"),
            "la cartella `re/` della stanza sporca",
        ),
        (
            format!("{home}\\README.md"),
            "il README della stanza sporca",
        ),
        (home.clone(), "la cartella della stanza sporca"),
        (
            format!("{DIRTY_ROOM}\\re\\"),
            "la cartella `re/` della stanza sporca",
        ),
        (
            format!("{DIRTY_ROOM}\\README.md"),
            "il README della stanza sporca",
        ),
        (DIRTY_ROOM.to_owned(), "la cartella della stanza sporca"),
    ];
    // A path in backticks loses them, so that the text reads as prose.
    let quoted = paths.iter().map(|(old, new)| (format!("`{old}`"), *new));
    quoted
        .chain(paths.iter().map(|(old, new)| (old.clone(), *new)))
        .chain(std::iter::once((USER.to_owned(), "<utente>")))
        .map(|(old, new)| format!("literal:{old}==>{new}\n"))
        .collect()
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

/// Strings that no object of the export may contain, compared without case
/// (ADR 0031, point 5).
fn forbidden() -> Vec<String> {
    [
        USER.to_owned(),
        "<nome breve>".to_owned(),
        PRIVATE_EMAIL.to_owned(),
        DIRTY_ROOM.to_owned(),
        DIRTY_ROOM.replace('\\', "/"),
        DIRTY_ROOM.replace('\\', "\\\\"),
    ]
    .into_iter()
    .map(|word| word.to_ascii_lowercase())
    .collect()
}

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
    rewrite(&next)?;
    verify(&next)?;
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

fn rewrite(next: &Path) -> Result<(), String> {
    let rules = next.join(".git").join("ricuci-export-replace.txt");
    std::fs::write(&rules, replacements())
        .map_err(|err| format!("cannot write {}: {err}", rules.display()))?;
    let mut command = Command::new("git");
    command.args(["filter-repo", "--quiet", "--invert-paths"]);
    for path in PRIVATE_PATHS {
        command.args(["--path", path]);
    }
    command
        .arg("--replace-text")
        .arg(&rules)
        .args(["--message-callback", MESSAGE_CALLBACK])
        .arg("--email-callback")
        .arg(format!(
            "return b'{PUBLIC_EMAIL}' if email.lower() == b'{PRIVATE_EMAIL}' else email"
        ));
    status(command, next)?;
    // filter-repo prunes the old objects; this makes sure no copy is left.
    let mut command = Command::new("git");
    command.args(["gc", "--quiet", "--prune=now"]);
    status(command, next)
}

/// The checks of ADR 0031, point 5, on every object of the export.
fn verify(next: &Path) -> Result<(), String> {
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
        if let Some(private) = PRIVATE_PATHS
            .iter()
            .find(|p| name == p.trim_end_matches('/') || name.starts_with(*p))
        {
            return Err(format!(
                "private path {private} still in the history: {name}"
            ));
        }
    }

    let people = git_out(next, &["log", "--all", "--format=%an <%ae>%n%cn <%ce>"])?;
    for person in people.lines().filter(|l| !l.is_empty()) {
        if person.to_ascii_lowercase().contains(PRIVATE_EMAIL) {
            return Err(format!("private address in the history: {person}"));
        }
    }

    let found = scan_objects(next)?;
    if let Some((id, word)) = found {
        return Err(format!("object {id} contains `{word}`"));
    }
    Ok(())
}

/// The first object that contains a forbidden string, with the string.
fn scan_objects(next: &Path) -> Result<Option<(String, String)>, String> {
    let forbidden = forbidden();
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
    fn finds_forbidden_words_without_case() {
        let mut body = format!("Path C:\\Users\\{}\\x", USER.to_ascii_uppercase()).into_bytes();
        body.make_ascii_lowercase();
        assert!(forbidden().iter().any(|w| contains(&body, w.as_bytes())));
        assert!(!contains(b"nothing here", USER.as_bytes()));
    }

    #[test]
    fn replacements_put_the_longest_path_first() {
        let rules = replacements();
        let first = rules.lines().next().expect("a rule");
        assert!(first.starts_with("literal:`C:"), "{first}");
        assert!(
            rules
                .lines()
                .last()
                .expect("a rule")
                .ends_with("==><utente>")
        );
        assert!(!rules.contains(".md==>la cartella"));
    }

    #[test]
    fn private_paths_cover_the_internal_files() {
        for path in ["CLAUDE.md", ".claude/", "docs/plans/", "samples/", "spec/"] {
            assert!(PRIVATE_PATHS.contains(&path), "{path}");
        }
    }

    #[test]
    fn sibling_adds_a_suffix() {
        let next = sibling(Path::new("C:/dev/public"), "next").expect("name");
        assert_eq!(next, Path::new("C:/dev/public.next"));
    }
}
