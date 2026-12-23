// SPDX-License-Identifier: AGPL-3.0-or-later

//! `cargo xtask threads`: the shipped thread catalogues
//! (`crates/ricuci-threads/src/catalogs.rs`) from `data/threads/`
//! (ADR 0026, point 2).
//!
//! Sources, each cited in `NOTICE` and in `data/threads/README.md`:
//! - Ink/Stitch palettes (`data/threads/inkstitch/*.gpl`, GPL-3.0-or-later),
//!   with brand and line from `data/threads/inkstitch/catalogs.tsv`;
//! - KXStitch floss schemes (`data/threads/kxstitch/*.xml`,
//!   GPL-2.0-or-later, used under GPL-3.0);
//! - the format charts of pyembroidery already in `ricuci-formats`
//!   (`crates/ricuci-formats/src/charts/{jef,sew,hus,shv}.rs`, MIT): Janome
//!   and Husqvarna Viking, whose Ink/Stitch palettes are left out.
//!
//! Every file is read as untrusted data: UTF-8 only, colours in 0–255, texts
//! at most 200 bytes, a code kept once per catalogue (the first). The test
//! `ricuci-threads --test threads` checks the result.

use std::fmt::Write as _;
use std::path::Path;

/// Longest code or name, bytes.
const MAX_TEXT: usize = 200;

struct Source {
    id: &'static str,
    name: &'static str,
    url: &'static str,
    licence: &'static str,
}

const INKSTITCH: Source = Source {
    id: "inkstitch",
    name: "Ink/Stitch",
    url: "https://github.com/inkstitch/inkstitch/tree/17704fb6ee8b0a73c3695f03b7f642389852b091/palettes",
    licence: "GPL-3.0-or-later",
};
const KXSTITCH: Source = Source {
    id: "kxstitch",
    name: "KXStitch",
    url: "https://invent.kde.org/graphics/kxstitch/-/tree/cc0743a5ccbf03601b2ec5eb9e4f662e9d08feee/schemes",
    licence: "GPL-2.0-or-later",
};
const PYEMBROIDERY: Source = Source {
    id: "pyembroidery",
    name: "pyembroidery",
    url: "https://github.com/inkstitch/pyembroidery",
    licence: "MIT",
};

struct Entry {
    code: String,
    name: String,
    rgb: u32,
}

struct Catalog {
    id: String,
    brand: String,
    line: String,
    source: &'static Source,
    entries: Vec<Entry>,
}

impl Catalog {
    fn new(id: &str, brand: &str, line: &str, source: &'static Source) -> Self {
        Self {
            id: id.to_owned(),
            brand: brand.to_owned(),
            line: line.to_owned(),
            source,
            entries: Vec::new(),
        }
    }

    /// Adds a thread; a code already present, or an empty thread, is skipped.
    fn push(&mut self, code: &str, name: &str, rgb: [u32; 3]) -> Result<(), String> {
        let (code, name) = (code.trim(), name.trim());
        if code.len() > MAX_TEXT || name.len() > MAX_TEXT {
            return Err(format!("{}: text longer than {MAX_TEXT} bytes", self.id));
        }
        if rgb.iter().any(|c| *c > 255) {
            return Err(format!("{}: colour {rgb:?} out of range", self.id));
        }
        if code.is_empty() && name.is_empty() {
            return Ok(());
        }
        if !code.is_empty() && self.entries.iter().any(|e| e.code == code) {
            return Ok(());
        }
        self.entries.push(Entry {
            code: code.to_owned(),
            name: name.to_owned(),
            rgb: (rgb[0] << 16) | (rgb[1] << 8) | rgb[2],
        });
        Ok(())
    }
}

fn read(path: &Path) -> Result<String, String> {
    let bytes =
        std::fs::read(path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    String::from_utf8(bytes).map_err(|_| format!("{} is not UTF-8", path.display()))
}

/// The threads of a GIMP palette: `R G B name code` lines.
fn gpl(catalog: &mut Catalog, text: &str) -> Result<(), String> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty()
            || line.starts_with('#')
            || line.starts_with("GIMP Palette")
            || line.starts_with("Name:")
            || line.starts_with("Columns:")
        {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let [r, g, b, rest @ ..] = tokens.as_slice() else {
            return Err(format!("{}: line `{line}`", catalog.id));
        };
        let channel = |s: &str| {
            s.parse::<u32>()
                .map_err(|_| format!("{}: line `{line}`", catalog.id))
        };
        let rgb = [channel(r)?, channel(g)?, channel(b)?];
        let (code, name) = match rest {
            [] => ("", String::new()),
            [only] => (*only, String::new()),
            [name @ .., code] => (*code, name.join(" ")),
        };
        catalog.push(code, &name, rgb)?;
    }
    Ok(())
}

/// The text between `<tag>` and `</tag>` in `block`, entities decoded.
fn tag(block: &str, name: &str) -> Option<String> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let start = block.find(&open)? + open.len();
    let end = start + block[start..].find(&close)?;
    Some(
        block[start..end]
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

/// The threads of a KXStitch floss scheme.
fn kxstitch(catalog: &mut Catalog, text: &str) -> Result<(), String> {
    for block in text.split("<floss>").skip(1) {
        let block = block.split("</floss>").next().unwrap_or_default();
        let code = tag(block, "name").unwrap_or_default();
        let name = tag(block, "description").unwrap_or_default();
        let channel = |t: &str| -> Result<u32, String> {
            tag(block, t)
                .and_then(|v| v.trim().parse().ok())
                .ok_or_else(|| format!("{}: floss `{code}` without {t}", catalog.id))
        };
        let rgb = [channel("red")?, channel("green")?, channel("blue")?];
        catalog.push(&code, &name, rgb)?;
    }
    Ok(())
}

/// The value of `field: "…"` or `field: 0x…` after `from` in `text`.
fn field<'a>(text: &'a str, field: &str) -> Option<(&'a str, usize)> {
    let key = format!("{field}: ");
    let start = text.find(&key)? + key.len();
    let rest = &text[start..];
    if let Some(quoted) = rest.strip_prefix('"') {
        let end = quoted.find('"')?;
        Some((&quoted[..end], start + end + 2))
    } else {
        let end = rest.find(',')?;
        Some((&rest[..end], start + end))
    }
}

/// The threads of a format chart of `ricuci-formats` (Rust source).
fn chart(catalog: &mut Catalog, text: &str) -> Result<(), String> {
    let mut rest = text;
    while let Some(at) = rest.find("ChartThread {") {
        rest = &rest[at + "ChartThread {".len()..];
        let (rgb, used) =
            field(rest, "rgb").ok_or_else(|| format!("{}: chart without rgb", catalog.id))?;
        let hex = rgb.trim().trim_start_matches("0x").replace('_', "");
        let rgb =
            u32::from_str_radix(&hex, 16).map_err(|_| format!("{}: colour `{rgb}`", catalog.id))?;
        let after = &rest[used..];
        let (name, _) = field(after, "description")
            .ok_or_else(|| format!("{}: chart without description", catalog.id))?;
        let (code, _) = field(after, "catalog")
            .ok_or_else(|| format!("{}: chart without catalog", catalog.id))?;
        catalog.push(code, name, [rgb >> 16, (rgb >> 8) & 0xFF, rgb & 0xFF])?;
    }
    Ok(())
}

fn lit(s: &str) -> String {
    format!("{s:?}")
}

/// Generates the catalogues.
pub fn run(root: &Path) -> Result<(), String> {
    let data = root.join("data").join("threads");
    let mut catalogs = Vec::new();

    let map = read(&data.join("inkstitch").join("catalogs.tsv"))?;
    for line in map.lines().skip(1).filter(|l| !l.trim().is_empty()) {
        let cells: Vec<&str> = line.split('\t').collect();
        let [file, id, brand, catalog_line] = cells[..] else {
            return Err(format!("catalogs.tsv: line `{line}`"));
        };
        let mut catalog = Catalog::new(id, brand, catalog_line, &INKSTITCH);
        gpl(&mut catalog, &read(&data.join("inkstitch").join(file))?)?;
        catalogs.push(catalog);
    }
    for (file, id, brand) in [
        ("dmc.xml", "dmc-floss", "DMC"),
        ("anchor.xml", "anchor-floss", "Anchor"),
        ("madeira.xml", "madeira-floss", "Madeira"),
    ] {
        let mut catalog = Catalog::new(id, brand, "Mouliné (ricamo a mano)", &KXSTITCH);
        kxstitch(&mut catalog, &read(&data.join("kxstitch").join(file))?)?;
        catalogs.push(catalog);
    }
    let charts = root
        .join("crates")
        .join("ricuci-formats")
        .join("src")
        .join("charts");
    for (file, id, brand, catalog_line) in [
        ("jef.rs", "janome-jef", "Janome", "Tabella JEF"),
        ("sew.rs", "janome-sew", "Janome", "Tabella SEW"),
        (
            "hus.rs",
            "husqvarna-viking-hus",
            "Husqvarna Viking",
            "Tabella HUS",
        ),
        (
            "shv.rs",
            "husqvarna-viking-shv",
            "Husqvarna Viking",
            "Tabella SHV",
        ),
    ] {
        let mut catalog = Catalog::new(id, brand, catalog_line, &PYEMBROIDERY);
        chart(&mut catalog, &read(&charts.join(file))?)?;
        catalogs.push(catalog);
    }
    catalogs.retain(|c| !c.entries.is_empty());
    catalogs.sort_by(|a, b| {
        (a.brand.to_lowercase(), a.line.to_lowercase(), &a.id).cmp(&(
            b.brand.to_lowercase(),
            b.line.to_lowercase(),
            &b.id,
        ))
    });

    let mut out = String::from(
        "// SPDX-License-Identifier: AGPL-3.0-or-later\n\n\
         //! The shipped catalogues. Generated by `cargo xtask threads` from\n\
         //! `data/threads/` and the format charts of `ricuci-formats`: do not edit by\n\
         //! hand. Sources and licences: `data/threads/README.md` and `NOTICE`.\n\n\
         use crate::{Catalog, Source, ThreadEntry};\n\n",
    );
    for source in [&INKSTITCH, &KXSTITCH, &PYEMBROIDERY] {
        let _ = writeln!(
            out,
            "static {}: Source = Source {{\n    id: {},\n    name: {},\n    url: {},\n    licence: {},\n}};\n",
            source.id.to_uppercase(),
            lit(source.id),
            lit(source.name),
            lit(source.url),
            lit(source.licence)
        );
    }
    let mut total = 0;
    for (index, catalog) in catalogs.iter().enumerate() {
        out.push_str("#[rustfmt::skip]\n");
        let _ = writeln!(
            out,
            "static ENTRIES_{index}: [ThreadEntry; {}] = [",
            catalog.entries.len()
        );
        for e in &catalog.entries {
            let _ = writeln!(
                out,
                "    ThreadEntry {{ code: {}, name: {}, rgb: 0x{:06X} }},",
                lit(&e.code),
                lit(&e.name),
                e.rgb
            );
        }
        out.push_str("];\n\n");
        total += catalog.entries.len();
    }
    out.push_str("/// The shipped catalogues, in a stable order (brand, then line).\n");
    let _ = writeln!(out, "pub static CATALOGS: &[Catalog] = &[");
    for (index, catalog) in catalogs.iter().enumerate() {
        let _ = writeln!(
            out,
            "    Catalog {{\n        id: {},\n        brand: {},\n        line: {},\n        source: &{},\n        entries: &ENTRIES_{index},\n    }},",
            lit(&catalog.id),
            lit(&catalog.brand),
            lit(&catalog.line),
            catalog.source.id.to_uppercase()
        );
    }
    out.push_str("];\n");
    let target = root
        .join("crates")
        .join("ricuci-threads")
        .join("src")
        .join("catalogs.rs");
    std::fs::write(&target, out)
        .map_err(|err| format!("cannot write {}: {err}", target.display()))?;
    println!(
        "threads: {} catalogues, {total} threads, in {}",
        catalogs.len(),
        target.display()
    );
    Ok(())
}
