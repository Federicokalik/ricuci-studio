// SPDX-License-Identifier: AGPL-3.0-or-later

//! `cargo xtask preview`: for each case of `spec/DIRETTIVE-MOTORE.md` §8.3, the
//! stitches of Ricuci next to the stitches of the PE-DESIGN sample, as SVG, with
//! an `index.html`. A visual check for the coordinator.

#[allow(dead_code)]
#[path = "../../crates/ricuci-stitch/tests/common/cases.rs"]
mod cases;
#[allow(dead_code, clippy::panic, clippy::unwrap_used, clippy::expect_used)]
#[path = "../../crates/ricuci-stitch/tests/common/pec.rs"]
mod pec;

use std::path::Path;

use ricuci_stitch::{
    FillParams, Kind, RunningParams, SatinParams, StitchError, StitchPoint, fill, running,
    satin_line,
};

/// Side of one panel, px.
const PANEL: f64 = 440.0;
/// Space between the two panels, px.
const GAP: f64 = 20.0;
/// Margin between the drawing and the panel border, px.
const MARGIN: f64 = 20.0;

/// One case of the preview.
struct Case {
    /// Case number, as in `spec/DIRETTIVE-MOTORE.md` §8.3.
    name: &'static str,
    /// File name in `samples/pe11/`.
    sample: &'static str,
    /// Short description, shown on the page.
    title: &'static str,
    /// The stitches Ricuci produces for this case.
    generate: fn() -> Result<Vec<StitchPoint>, StitchError>,
}

const CASES: [Case; 15] = [
    Case {
        name: "19",
        sample: "19-rect-line-run.pes",
        title: "running, pitch 2.0",
        generate: || running(&cases::rect_30x20(), &RunningParams::default()),
    },
    Case {
        name: "19b",
        sample: "19b-rect-line-run-pitch3.pes",
        title: "running, pitch 3.0",
        generate: || {
            running(
                &cases::rect_30x20(),
                &RunningParams {
                    pitch: 3.0,
                    ..RunningParams::default()
                },
            )
        },
    },
    Case {
        name: "22",
        sample: "22-outline-bezier.pes",
        title: "running, curve",
        generate: || running(&cases::curve_22(), &RunningParams::default()),
    },
    Case {
        name: "20",
        sample: "20-rect-line-zigzag.pes",
        title: "satin 2 mm",
        generate: || satin_line(&cases::rect_30x20(), &SatinParams::default()),
    },
    Case {
        name: "20b",
        sample: "20b-rect-zigzag-4mm.pes",
        title: "satin 4 mm",
        generate: || {
            satin_line(
                &cases::rect_30x20(),
                &SatinParams {
                    width: 4.0,
                    ..SatinParams::default()
                },
            )
        },
    },
    Case {
        name: "20c",
        sample: "20c-rect-zigzag-underlay-off.pes",
        title: "satin, no underlay",
        generate: || {
            satin_line(
                &cases::rect_30x20(),
                &SatinParams {
                    underlay: false,
                    ..SatinParams::default()
                },
            )
        },
    },
    Case {
        name: "20d",
        sample: "20d-rect-zigzag-density6.pes",
        title: "satin, density 6",
        generate: || {
            satin_line(
                &cases::rect_30x20(),
                &SatinParams {
                    density: 6.0,
                    ..SatinParams::default()
                },
            )
        },
    },
    Case {
        name: "10",
        sample: "10-rect-fill.pes",
        title: "fill base",
        generate: || fill(&cases::region(cases::rect_30x20()), &FillParams::default()),
    },
    Case {
        name: "11",
        sample: "11-rect-density.pes",
        title: "fill density 6",
        generate: || {
            fill(
                &cases::region(cases::rect_30x20()),
                &FillParams {
                    density: 6.0,
                    ..FillParams::default()
                },
            )
        },
    },
    Case {
        name: "12",
        sample: "12-rect-direction.pes",
        title: "fill 90°",
        generate: || {
            fill(
                &cases::region(cases::rect_30x20()),
                &FillParams {
                    angle_deg: 90.0,
                    ..FillParams::default()
                },
            )
        },
    },
    Case {
        name: "13",
        sample: "13-rect-underlay-off.pes",
        title: "fill, no underlay",
        generate: || {
            fill(
                &cases::region(cases::rect_30x20()),
                &FillParams {
                    underlay: false,
                    ..FillParams::default()
                },
            )
        },
    },
    Case {
        name: "14",
        sample: "14-rect-pullcomp.pes",
        title: "fill, pull comp 0.4",
        generate: || {
            fill(
                &cases::region(cases::rect_30x20()),
                &FillParams {
                    pull_comp: 0.4,
                    ..FillParams::default()
                },
            )
        },
    },
    Case {
        name: "17",
        sample: "17-rect-rotated.pes",
        title: "fill, rotated 30°",
        generate: || {
            fill(
                &cases::region(cases::rect_rotated_30()),
                &FillParams {
                    angle_deg: cases::ROTATED_FILL_ANGLE,
                    ..FillParams::default()
                },
            )
        },
    },
    Case {
        name: "18",
        sample: "18-rect-scaled.pes",
        title: "fill 60 × 40",
        generate: || fill(&cases::region(cases::rect_60x40()), &FillParams::default()),
    },
    Case {
        name: "21",
        sample: "21-ellipse-fill.pes",
        title: "fill ellipse",
        generate: || {
            fill(
                &cases::region(cases::ellipse_30x20()),
                &FillParams::default(),
            )
        },
    },
];

/// Writes the SVG of every case and `index.html` to `target/preview/`, then
/// prints the path of the page.
///
/// # Errors
///
/// A message if a sample cannot be read or a file cannot be written.
pub fn run(root: &Path) -> Result<(), String> {
    let dir = root.join("target").join("preview");
    std::fs::create_dir_all(&dir).map_err(|err| write_error(&dir, &err))?;

    let mut sections = String::new();
    for case in &CASES {
        let theirs = read_sample(root, case.sample)?;
        let (ours, error) = match (case.generate)() {
            Ok(points) => (points, None),
            Err(err) => (Vec::new(), Some(err.to_string())),
        };
        let path = dir.join(format!("{}.svg", case.name));
        std::fs::write(&path, svg(&ours, &theirs)).map_err(|err| write_error(&path, &err))?;
        sections.push_str(&section(case, &ours, &theirs, error.as_deref()));
    }

    let index = dir.join("index.html");
    std::fs::write(&index, page(&sections)).map_err(|err| write_error(&index, &err))?;
    println!("preview: {}", index.display());
    Ok(())
}

/// Reads the stitches of a PE-DESIGN sample. `pec::read_sample` resolves the
/// samples from the manifest directory of the crate under test, which is not
/// this crate's, so the file is read here and parsed by the shared reader.
fn read_sample(root: &Path, name: &str) -> Result<Vec<StitchPoint>, String> {
    let path = root.join("samples").join("pe11").join(name);
    let bytes =
        std::fs::read(&path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    pec::parse(&bytes)
        .map(|design| design.points)
        .map_err(|err| format!("{name}: {err}"))
}

fn write_error(path: &Path, err: &std::io::Error) -> String {
    format!("cannot write {}: {err}", path.display())
}

/// The `<section>` of one case: heading, stitch counts, optional error and the
/// SVG.
fn section(
    case: &Case,
    ours: &[StitchPoint],
    theirs: &[StitchPoint],
    error: Option<&str>,
) -> String {
    let count = |points: &[StitchPoint]| points.iter().filter(|p| p.kind == Kind::Stitch).count();
    let (ricuci, pe_design) = (count(ours), count(theirs));
    let mut html = format!(
        "<section>\n<h2>{} · {}</h2>\n<p>Ricuci: {ricuci} stitches · PE-DESIGN: {pe_design} stitches</p>\n",
        case.name, case.title
    );
    if let Some(error) = error {
        html.push_str(&format!("<p class=\"error\">{error}</p>\n"));
    }
    html.push_str(&format!(
        "<img src=\"{}.svg\" width=\"900\" alt=\"case {}\">\n</section>\n",
        case.name, case.name
    ));
    html
}

/// The whole page: white background, minimal inline CSS.
fn page(sections: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <title>Ricuci · stitch preview</title>\n<style>\n\
         body {{ background: #fff; color: #111827; font-family: sans-serif; margin: 24px; }}\n\
         section {{ margin-bottom: 32px; }}\n\
         h2 {{ font-size: 18px; margin: 0 0 4px; }}\n\
         p {{ margin: 0 0 8px; font-size: 14px; }}\n\
         .error {{ color: #dc2626; }}\n\
         img {{ max-width: 100%; height: auto; border: 1px solid #e5e7eb; }}\n\
         </style>\n</head>\n<body>\n{sections}</body>\n</html>\n"
    )
}

/// One SVG with the two panels side by side: Ricuci on the left, PE-DESIGN on
/// the right.
fn svg(ours: &[StitchPoint], theirs: &[StitchPoint]) -> String {
    let width = 2.0 * PANEL + GAP;
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">\n",
        num(width),
        num(PANEL),
        num(width),
        num(PANEL)
    );
    out.push_str(&panel(ours, 0.0, "Ricuci"));
    out.push_str(&panel(theirs, PANEL + GAP, "PE-DESIGN"));
    out.push_str("</svg>\n");
    out
}

/// One panel at horizontal offset `dx`: the records scaled to fit, with the
/// title in its top-left corner.
fn panel(points: &[StitchPoint], dx: f64, title: &str) -> String {
    let mut out = format!(
        "<text x=\"{}\" y=\"16\" font-family=\"sans-serif\" font-size=\"14\">{title}</text>\n",
        num(dx + 4.0)
    );
    if points.is_empty() {
        out.push_str(&format!(
            "<text x=\"{}\" y=\"{}\" font-family=\"sans-serif\" font-size=\"14\" text-anchor=\"middle\">no stitches</text>\n",
            num(dx + PANEL / 2.0),
            num(PANEL / 2.0)
        ));
        return out;
    }

    let frame = Frame::fit(points, dx);
    for pair in points.windows(2) {
        let (prev, cur) = (&pair[0], &pair[1]);
        let (a, b) = (frame.at(prev), frame.at(cur));
        match cur.kind {
            Kind::Stitch if prev.kind != Kind::Jump => {
                out.push_str(&line(a, b, "stroke=\"#1f2937\" stroke-width=\"0.6\""));
            }
            Kind::Jump => {
                out.push_str(&line(
                    a,
                    b,
                    "stroke=\"#dc2626\" stroke-dasharray=\"3 2\" stroke-width=\"0.6\"",
                ));
            }
            Kind::Trim => out.push_str(&circle(b, "3", "fill=\"#dc2626\"")),
            Kind::Stop => out.push_str(&circle(b, "3", "fill=\"#2563eb\"")),
            Kind::Stitch => {}
        }
    }

    for p in points.iter().filter(|p| p.kind == Kind::Stitch) {
        out.push_str(&circle(frame.at(p), "0.9", "fill=\"#2563eb\""));
    }
    if let Some(p) = points.iter().find(|p| p.kind == Kind::Stitch) {
        out.push_str(&circle(frame.at(p), "3", "fill=\"#16a34a\""));
    }
    if let Some(p) = points.iter().rev().find(|p| p.kind == Kind::Stitch) {
        out.push_str(&circle(frame.at(p), "3", "fill=\"#ea580c\""));
    }
    out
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
    /// Fits `points` into the panel at offset `dx`, keeping `MARGIN` around.
    fn fit(points: &[StitchPoint], dx: f64) -> Self {
        let (x0, x1) = span(points.iter().map(|p| p.x));
        let (y0, y1) = span(points.iter().map(|p| p.y));
        let (w, h) = (x1 - x0, y1 - y0);
        let avail = PANEL - 2.0 * MARGIN;
        let scale = match (w > 0.0, h > 0.0) {
            (true, true) => (avail / w).min(avail / h),
            (true, false) => avail / w,
            (false, true) => avail / h,
            (false, false) => 1.0,
        };
        Self {
            dx,
            x0,
            y0,
            left: MARGIN + (avail - w * scale) / 2.0,
            top: MARGIN + (avail - h * scale) / 2.0,
            scale,
        }
    }

    /// The pixel position of a record.
    fn at(self, p: &StitchPoint) -> (f64, f64) {
        (
            self.dx + self.left + (f64::from(p.x) - self.x0) * self.scale,
            self.top + (f64::from(p.y) - self.y0) * self.scale,
        )
    }
}

/// Smallest and largest value, as `f64`. The iterator must not be empty.
fn span(values: impl Iterator<Item = i32>) -> (f64, f64) {
    let (lo, hi) = values.fold((i32::MAX, i32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
    (f64::from(lo), f64::from(hi))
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

#[cfg(test)]
mod tests {
    use super::{CASES, Kind, StitchPoint, svg};

    #[test]
    fn two_empty_panels_say_no_stitches() {
        assert_eq!(svg(&[], &[]).matches("no stitches").count(), 2);
    }

    #[test]
    fn stitches_and_jumps_are_drawn() {
        let points = [
            StitchPoint {
                x: 0,
                y: 0,
                kind: Kind::Stitch,
            },
            StitchPoint {
                x: 100,
                y: 0,
                kind: Kind::Stitch,
            },
            StitchPoint {
                x: 100,
                y: 50,
                kind: Kind::Jump,
            },
        ];
        let out = svg(&points, &points);
        assert!(out.contains("<line"));
        assert!(out.contains("<circle"));
    }

    #[test]
    fn case_table_has_fifteen_unique_names() {
        assert_eq!(CASES.len(), 15);
        let names: std::collections::BTreeSet<&str> = CASES.iter().map(|c| c.name).collect();
        assert_eq!(names.len(), 15);
    }
}
