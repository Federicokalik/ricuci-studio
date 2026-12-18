// SPDX-License-Identifier: AGPL-3.0-or-later

//! `cargo xtask preview-formats [<dir>]`: for each machine file of the TS
//! corpus, of the PE-DESIGN samples and of an optional directory, the records
//! read by Ricuci next to the records of the TypeScript oracle (its golden
//! read file), as SVG, with an `index.html`. A visual check for the coordinator
//! of the format port (P3).

// The shared file allows dead code and the panics of its test helpers itself.
#[path = "../../crates/ricuci-formats/tests/common/golden.rs"]
mod golden;

use std::path::{Path, PathBuf};

use golden::{Golden, Outcome};
use ricuci_doc::machine::{Command, Extents, MachineDesign};
use ricuci_formats::Format;

/// Usage line, shown on wrong arguments.
const USAGE: &str = "usage: cargo xtask preview-formats [<dir>]";
/// Side of one panel, px.
const PANEL: f64 = 440.0;
/// Space between two panels, px.
const GAP: f64 = 20.0;
/// Margin between the drawing and the panel border, px.
const MARGIN: f64 = 20.0;
/// Height of the caption under the panels, px.
const CAPTION: f64 = 60.0;
/// Colour of the stitches of a colour block with no thread.
const DEFAULT_COLOUR: &str = "#1f2937";

/// A directory of machine files to preview.
struct Source {
    /// Label in the index, for example `corpus TS`.
    label: String,
    /// Directory of the machine files.
    dir: PathBuf,
    /// Directory of the golden read files, when the oracle has them.
    golden: Option<PathBuf>,
    /// Whether the subdirectories are read too.
    recursive: bool,
}

/// One panel of a preview: the design it shows, or why there is none.
struct Side {
    /// Heading of the panel.
    title: &'static str,
    /// The design, or the error of the reader or of the golden file.
    design: Result<MachineDesign, String>,
}

/// One machine file of the preview, with its panels.
struct Entry {
    /// Name of the file, without the directory; the SVG is `<name>.svg`.
    name: String,
    /// Label of the directory the file comes from.
    source: String,
    /// Ricuci's reading of the file.
    ricuci: Side,
    /// The oracle's records, when the file has a golden read file.
    oracle: Option<Side>,
}

/// Writes the SVG of every file and `index.html` to `target/preview/formats/`,
/// then prints the path of the page.
///
/// # Errors
///
/// A message if the arguments are wrong, a directory cannot be read, or a file
/// cannot be written.
pub fn run(root: &Path, args: &[String]) -> Result<(), String> {
    let mut sources = vec![
        Source {
            label: "corpus TS".to_owned(),
            dir: root.join("crates/ricuci-formats/tests/corpus/ts"),
            golden: Some(root.join("crates/ricuci-formats/tests/golden/read/ts")),
            recursive: false,
        },
        Source {
            label: "campioni PE-DESIGN".to_owned(),
            dir: root.join("samples").join("pe11"),
            golden: Some(root.join("crates/ricuci-formats/tests/golden/read/pe11")),
            recursive: false,
        },
    ];
    match args {
        [] => {}
        [dir] => sources.push(Source {
            label: dir.clone(),
            dir: PathBuf::from(dir),
            golden: None,
            recursive: true,
        }),
        _ => return Err(USAGE.to_owned()),
    }

    let mut entries = Vec::new();
    for source in &sources {
        entries.extend(collect(source)?);
    }

    let dir = root.join("target").join("preview").join("formats");
    std::fs::create_dir_all(&dir).map_err(|err| write_error(&dir, &err))?;
    clear_svgs(&dir)?;
    for entry in &entries {
        let path = dir.join(format!("{}.svg", entry.name));
        std::fs::write(&path, svg(entry)).map_err(|err| write_error(&path, &err))?;
    }
    let index = dir.join("index.html");
    std::fs::write(&index, page(&entries)).map_err(|err| write_error(&index, &err))?;
    println!("preview-formats: {}", index.display());
    Ok(())
}

/// The entries of one directory: every file whose format is known, from its
/// signature or from its extension. Other files are not machine files and are
/// skipped.
fn collect(source: &Source) -> Result<Vec<Entry>, String> {
    let mut entries = Vec::new();
    for path in machine_files(&source.dir, source.recursive)? {
        let bytes = std::fs::read(&path);
        let format = bytes
            .as_deref()
            .ok()
            .and_then(ricuci_formats::detect)
            .or_else(|| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .and_then(Format::from_name)
            });
        let Some(format) = format else {
            continue;
        };
        let name = relative_name(&source.dir, &path);
        let ricuci = Side {
            title: "Ricuci",
            design: match &bytes {
                Ok(data) => ricuci_formats::read(format, data).map_err(|err| err.to_string()),
                Err(err) => Err(format!("cannot read the file: {err}")),
            },
        };
        let oracle = source
            .golden
            .as_ref()
            .map(|dir| oracle_side(&dir.join(format!("{name}.txt"))));
        entries.push(Entry {
            name,
            source: source.label.clone(),
            ricuci,
            oracle,
        });
    }
    Ok(entries)
}

/// The oracle's panel: the records of its golden read file.
fn oracle_side(path: &Path) -> Side {
    let design = if path.is_file() {
        let golden = Golden::load(path);
        match golden.outcome() {
            Outcome::Ok => Ok(golden.design()),
            Outcome::Error { kind, reason } => Err(format!("oracle error: {kind} {reason}")),
        }
    } else {
        Err(format!("no golden file: {}", path.display()))
    };
    Side {
        title: "Oracolo TS",
        design,
    }
}

/// The files under `dir`, sorted; the subdirectories only when `recursive`.
fn machine_files(dir: &Path, recursive: bool) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    let mut stack = vec![dir.to_owned()];
    while let Some(current) = stack.pop() {
        let entries = std::fs::read_dir(&current)
            .map_err(|err| format!("cannot read {}: {err}", current.display()))?;
        for entry in entries {
            let path = entry
                .map_err(|err| format!("cannot read {}: {err}", current.display()))?
                .path();
            if !path.is_dir() {
                files.push(path);
            } else if recursive {
                stack.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

/// The path of `path` under `base`, with the components joined by `_`: the
/// file name itself for a file of `base`.
fn relative_name(base: &Path, path: &Path) -> String {
    path.strip_prefix(base)
        .unwrap_or(path)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("_")
}

/// Removes the SVG files of an earlier run, so the directory holds only the
/// files of this one.
fn clear_svgs(dir: &Path) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|err| write_error(dir, &err))?;
    for entry in entries {
        let path = entry.map_err(|err| write_error(dir, &err))?.path();
        if path.extension().is_some_and(|ext| ext == "svg") {
            std::fs::remove_file(&path).map_err(|err| write_error(&path, &err))?;
        }
    }
    Ok(())
}

fn write_error(path: &Path, err: &std::io::Error) -> String {
    format!("cannot write {}: {err}", path.display())
}

/// The SVG of one entry: one panel for Ricuci, a second one for the oracle when
/// the file has a golden read file.
fn svg(entry: &Entry) -> String {
    let columns = if entry.oracle.is_some() { 2.0 } else { 1.0 };
    let width = columns * PANEL + (columns - 1.0) * GAP;
    let height = PANEL + CAPTION;
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">\n\
         <rect width=\"{}\" height=\"{}\" fill=\"#ffffff\"/>\n",
        num(width),
        num(height),
        num(width),
        num(height),
        num(width),
        num(height)
    );
    let mut dx = 0.0;
    out.push_str(&panel(&entry.ricuci, dx));
    if let Some(oracle) = &entry.oracle {
        dx += PANEL + GAP;
        out.push_str(&panel(oracle, dx));
    }
    out.push_str("</svg>\n");
    out
}

/// One panel at horizontal offset `dx`: the title, the drawing and the caption
/// under it.
fn panel(side: &Side, dx: f64) -> String {
    let mut out = format!(
        "<text x=\"{}\" y=\"16\" font-family=\"sans-serif\" font-size=\"14\">{}</text>\n",
        num(dx + 4.0),
        side.title
    );
    match &side.design {
        Ok(design) if design.records.iter().any(|r| r.command != Command::End) => {
            out.push_str(&strokes(design, Frame::fit(design.extents(), dx)));
            out.push_str(&caption(dx, PANEL + 18.0, &counts(design), "#111827"));
        }
        Ok(design) => {
            out.push_str(&centred(dx, "nessun record"));
            out.push_str(&caption(dx, PANEL + 18.0, &counts(design), "#111827"));
        }
        Err(error) => {
            out.push_str(&centred(dx, "nessun dato"));
            out.push_str(&caption(dx, PANEL + 18.0, "errore di lettura", "#dc2626"));
            out.push_str(&caption(dx, PANEL + 38.0, error, "#dc2626"));
        }
    }
    out
}

/// The line of counts under a panel: records, stitches and colours.
fn counts(design: &MachineDesign) -> String {
    let stitches = design
        .records
        .iter()
        .filter(|r| r.command == Command::Stitch)
        .count();
    format!(
        "record {} · punti {stitches} · colori {}",
        design.records.len(),
        design.threads.len()
    )
}

/// The strokes of a design: one polyline per run of consecutive stitches, in
/// the colour of its block; jumps are dashed red lines; a colour change moves
/// to the next thread.
fn strokes(design: &MachineDesign, frame: Frame) -> String {
    let mut out = String::new();
    let mut run: Vec<(f64, f64)> = Vec::new();
    let mut block = 0;
    let mut prev: Option<(f64, f64)> = None;
    for record in &design.records {
        let at = frame.at(record.x, record.y);
        match record.command {
            Command::Stitch => run.push(at),
            other => {
                flush(&mut out, &mut run, &colour(design, block));
                match other {
                    Command::Jump => {
                        if let Some(from) = prev {
                            out.push_str(&line(
                                from,
                                at,
                                "stroke=\"#dc2626\" stroke-dasharray=\"3 2\" stroke-width=\"0.6\"",
                            ));
                        }
                    }
                    Command::ColorChange => block += 1,
                    _ => {}
                }
            }
        }
        prev = Some(at);
    }
    flush(&mut out, &mut run, &colour(design, block));
    out
}

/// Writes the pending run as a polyline (or a dot, for one stitch) and empties
/// it.
fn flush(out: &mut String, run: &mut Vec<(f64, f64)>, colour: &str) {
    match run.as_slice() {
        [] => {}
        [only] => out.push_str(&circle(*only, "0.8", &format!("fill=\"{colour}\""))),
        points => {
            let list: Vec<String> = points
                .iter()
                .map(|(x, y)| format!("{},{}", num(*x), num(*y)))
                .collect();
            out.push_str(&format!(
                "<polyline points=\"{}\" fill=\"none\" stroke=\"{colour}\" stroke-width=\"0.6\" stroke-linejoin=\"round\"/>\n",
                list.join(" ")
            ));
        }
    }
    run.clear();
}

/// The colour of a colour block: its thread as `#rrggbb`.
fn colour(design: &MachineDesign, block: usize) -> String {
    design.threads.get(block).map_or_else(
        || DEFAULT_COLOUR.to_owned(),
        |thread| format!("#{:06x}", thread.rgb & 0xff_ffff),
    )
}

/// Maps machine records (0.1 mm, y down) to panel pixels: one scale on both
/// axes, the drawing centred in the panel.
#[derive(Clone, Copy)]
struct Frame {
    dx: f64,
    x0: f64,
    y0: f64,
    left: f64,
    top: f64,
    scale: f64,
}

impl Frame {
    /// Fits the extents into the panel at offset `dx`, keeping `MARGIN` around.
    fn fit(extents: Extents, dx: f64) -> Self {
        let (w, h) = (extents.width(), extents.height());
        let avail = PANEL - 2.0 * MARGIN;
        let scale = match (w > 0.0, h > 0.0) {
            (true, true) => (avail / w).min(avail / h),
            (true, false) => avail / w,
            (false, true) => avail / h,
            (false, false) => 1.0,
        };
        Self {
            dx,
            x0: extents.min_x,
            y0: extents.min_y,
            left: MARGIN + (avail - w * scale) / 2.0,
            top: MARGIN + (avail - h * scale) / 2.0,
            scale,
        }
    }

    /// The pixel position of a record.
    fn at(self, x: f64, y: f64) -> (f64, f64) {
        (
            self.dx + self.left + (x - self.x0) * self.scale,
            self.top + (y - self.y0) * self.scale,
        )
    }
}

/// The `index.html` page: a list of the files and one image per file.
fn page(entries: &[Entry]) -> String {
    let mut list = String::new();
    let mut sections = String::new();
    for entry in entries {
        let name = escape(&entry.name);
        list.push_str(&format!(
            "<li><a href=\"#{name}\">{name}</a> · {}</li>\n",
            escape(&entry.source)
        ));
        sections.push_str(&format!(
            "<section id=\"{name}\">\n<h2>{name}</h2>\n<img src=\"{name}.svg\" width=\"900\" alt=\"{name}\">\n</section>\n"
        ));
    }
    format!(
        "<!DOCTYPE html>\n<html lang=\"it\">\n<head>\n<meta charset=\"utf-8\">\n\
         <title>Ricuci · anteprima dei formati</title>\n<style>\n\
         body {{ background: #fff; color: #111827; font-family: sans-serif; margin: 24px; }}\n\
         section {{ margin-bottom: 32px; }}\n\
         h2 {{ font-size: 16px; margin: 0 0 4px; }}\n\
         img {{ max-width: 100%; height: auto; border: 1px solid #e5e7eb; }}\n\
         </style>\n</head>\n<body>\n<h1>Anteprima dei formati</h1>\n\
         <p>{} file</p>\n<ul>\n{list}</ul>\n{sections}</body>\n</html>\n",
        entries.len()
    )
}

/// A text line under a panel, at height `y`.
fn caption(dx: f64, y: f64, text: &str, colour: &str) -> String {
    format!(
        "<text x=\"{}\" y=\"{}\" font-family=\"sans-serif\" font-size=\"12\" fill=\"{colour}\">{}</text>\n",
        num(dx + 4.0),
        num(y),
        escape(text)
    )
}

/// A text in the middle of the panel.
fn centred(dx: f64, text: &str) -> String {
    format!(
        "<text x=\"{}\" y=\"{}\" font-family=\"sans-serif\" font-size=\"14\" text-anchor=\"middle\">{}</text>\n",
        num(dx + PANEL / 2.0),
        num(PANEL / 2.0),
        escape(text)
    )
}

fn line(a: (f64, f64), b: (f64, f64), attrs: &str) -> String {
    format!(
        "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" {attrs}/>\n",
        num(a.0),
        num(a.1),
        num(b.0),
        num(b.1)
    )
}

fn circle(center: (f64, f64), radius: &str, attrs: &str) -> String {
    format!(
        "<circle cx=\"{}\" cy=\"{}\" r=\"{radius}\" {attrs}/>\n",
        num(center.0),
        num(center.1)
    )
}

/// A coordinate with at most two decimals.
fn num(value: f64) -> String {
    format!("{value:.2}")
}

/// Text safe inside XML and HTML.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ricuci_doc::machine::{Record, Thread};

    fn design(records: Vec<Record>, threads: Vec<Thread>) -> MachineDesign {
        MachineDesign {
            records,
            threads,
            ..MachineDesign::default()
        }
    }

    #[test]
    fn an_error_panel_shows_the_error_in_red() {
        let side = Side {
            title: "Ricuci",
            design: Err("no reader for the pes format".to_owned()),
        };
        let out = panel(&side, 0.0);
        assert!(out.contains("no reader for the pes format"));
        assert!(out.contains("#dc2626"));
    }

    #[test]
    fn stitches_form_one_polyline_and_jumps_are_dashed() {
        let records = vec![
            Record::new(0.0, 0.0, Command::Stitch),
            Record::new(10.0, 0.0, Command::Stitch),
            Record::new(10.0, 5.0, Command::Jump),
            Record::new(20.0, 5.0, Command::Stitch),
            Record::new(20.0, 5.0, Command::End),
        ];
        let d = design(records, vec![Thread::rgb(0xff_0000)]);
        let out = strokes(&d, Frame::fit(d.extents(), 0.0));
        // The first two stitches make a polyline; the lone stitch after the jump is a dot.
        assert_eq!(out.matches("<polyline").count(), 1);
        assert_eq!(out.matches("<circle").count(), 1);
        assert_eq!(out.matches("#dc2626\" stroke-dasharray").count(), 1);
        assert!(out.contains("stroke=\"#ff0000\""));
    }

    #[test]
    fn colour_change_moves_to_the_next_thread() {
        let records = vec![
            Record::new(0.0, 0.0, Command::Stitch),
            Record::new(1.0, 0.0, Command::Stitch),
            Record::new(1.0, 1.0, Command::ColorChange),
            Record::new(2.0, 1.0, Command::Stitch),
            Record::new(3.0, 1.0, Command::Stitch),
        ];
        let threads = vec![Thread::rgb(0x00_00ff), Thread::rgb(0x00_ff00)];
        let d = design(records, threads);
        let out = strokes(&d, Frame::fit(d.extents(), 0.0));
        assert!(out.contains("stroke=\"#0000ff\""));
        assert!(out.contains("stroke=\"#00ff00\""));
    }

    #[test]
    fn empty_design_says_no_records() {
        let side = Side {
            title: "Oracolo TS",
            design: Ok(MachineDesign::default()),
        };
        assert!(panel(&side, 0.0).contains("nessun record"));
    }

    #[test]
    fn text_is_escaped() {
        assert_eq!(escape("a<b>&\"c\""), "a&lt;b&gt;&amp;&quot;c&quot;");
    }
}
