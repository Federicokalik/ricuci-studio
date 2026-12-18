// SPDX-License-Identifier: AGPL-3.0-or-later

//! `cargo xtask convert <in> <out> [--date YYYYMMDDHHmmss] [--label <text>]`:
//! reads a machine file and writes it in another format, printing the warnings
//! of the writer. A development command for the live run of P3.
//!
//! The input format comes from the signature of the bytes, or else from the
//! extension of the file name. The output format comes from the extension.

use std::path::Path;

use ricuci_formats::{Format, WriteOptions};

/// Usage line, shown on wrong arguments.
const USAGE: &str =
    "usage: cargo xtask convert <in> <out> [--date YYYYMMDDHHmmss] [--label <text>]";

/// Arguments of one conversion.
#[derive(Debug, PartialEq, Eq)]
struct Args {
    input: String,
    output: String,
    options: WriteOptions,
}

/// Runs `cargo xtask convert`, with the arguments after the command name.
///
/// # Errors
///
/// A message if the arguments are wrong, a format is unknown, or a file cannot
/// be read, converted or written.
pub fn run(args: &[String]) -> Result<(), String> {
    let Args {
        input,
        output,
        options,
    } = parse(args)?;

    let bytes = std::fs::read(&input).map_err(|err| format!("cannot read {input}: {err}"))?;
    let in_format = ricuci_formats::detect(&bytes)
        .or_else(|| file_format(&input))
        .ok_or_else(|| format!("unknown input format: {input}"))?;
    let out_format =
        file_format(&output).ok_or_else(|| format!("unknown output format: {output}"))?;

    let design = ricuci_formats::read(in_format, &bytes)
        .map_err(|err| format!("cannot read {input}: {err}"))?;
    let written = ricuci_formats::write(out_format, &design, &options)
        .map_err(|err| format!("cannot write {output}: {err}"))?;

    if let Some(parent) = Path::new(&output)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    }
    std::fs::write(&output, &written.bytes)
        .map_err(|err| format!("cannot write {output}: {err}"))?;

    println!("{input} -> {output} ({} bytes)", written.bytes.len());
    for warning in &written.warnings {
        println!("  warning: {}", warning.code.as_str());
    }
    Ok(())
}

/// The format named by the extension of the file name of `path`.
fn file_format(path: &str) -> Option<Format> {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(Format::from_name)
}

/// Parses the arguments: two paths, then the optional flags in any order.
fn parse(args: &[String]) -> Result<Args, String> {
    let mut positional = Vec::new();
    let mut options = WriteOptions::default();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--date" => options.date = Some(flag_value(&mut rest, "--date")?),
            "--label" => options.label = Some(flag_value(&mut rest, "--label")?),
            flag if flag.starts_with("--") => {
                return Err(format!("unknown option `{flag}`\n{USAGE}"));
            }
            _ => positional.push(arg.clone()),
        }
    }
    match <[String; 2]>::try_from(positional) {
        Ok([input, output]) => Ok(Args {
            input,
            output,
            options,
        }),
        Err(_) => Err(USAGE.to_owned()),
    }
}

/// The value after a flag.
fn flag_value<'a>(
    rest: &mut impl Iterator<Item = &'a String>,
    flag: &str,
) -> Result<String, String> {
    rest.next()
        .cloned()
        .ok_or_else(|| format!("`{flag}` needs a value\n{USAGE}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn parses_paths_and_flags() {
        let args = parse(&strings(&[
            "a.pes",
            "--label",
            "Rose",
            "b.dst",
            "--date",
            "20260101120000",
        ]))
        .expect("valid arguments");
        assert_eq!(args.input, "a.pes");
        assert_eq!(args.output, "b.dst");
        assert_eq!(args.options.label.as_deref(), Some("Rose"));
        assert_eq!(args.options.date.as_deref(), Some("20260101120000"));
    }

    #[test]
    fn rejects_missing_paths_and_unknown_flags() {
        assert!(parse(&strings(&["a.pes"])).is_err());
        assert!(parse(&strings(&["a.pes", "b.dst", "--colour", "red"])).is_err());
        assert!(parse(&strings(&["a.pes", "b.dst", "--label"])).is_err());
    }

    #[test]
    fn file_format_uses_the_file_name_only() {
        assert_eq!(file_format("target/out.dst"), Some(Format::Dst));
        assert_eq!(file_format("dir.v2/file"), None);
        assert_eq!(file_format("notes.txt"), None);
    }
}
