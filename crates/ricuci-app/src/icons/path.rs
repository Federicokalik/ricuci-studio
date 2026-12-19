// SPDX-License-Identifier: AGPL-3.0-or-later

//! SVG paths of the mockup icons (ADR 0015, point 3).
//!
//! [`parse`] reads the commands M, L, H, V, C, S, A and Z, absolute and
//! relative; arcs become cubic curves. The curves are flattened into points in
//! viewBox coordinates. A malformed path gives [`PathError`] and is skipped:
//! there is no panic on any input.
//!
//! [`paint`] draws the parsed subpaths with `epaint`: a stroke on the 24 grid
//! (scaled with the icon), dashed when the mockup gives a `stroke-dasharray`,
//! or a fill when the icon is filled.

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};

/// One continuous piece of a path, in viewBox coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct Subpath {
    /// Points of the flattened curve.
    pub points: Vec<Pos2>,
    /// The last point joins the first.
    pub closed: bool,
}

/// Why a path could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PathError;

/// Parses an SVG path into flattened subpaths.
///
/// # Errors
///
/// [`PathError`] when the path is empty, starts with something other than a
/// move, or holds an unknown command or a missing number.
pub fn parse(d: &str) -> Result<Vec<Subpath>, PathError> {
    parse_f64(d).map(|paths| {
        paths
            .into_iter()
            .map(|path| Subpath {
                points: path
                    .points
                    .into_iter()
                    .map(|p| Pos2::new(p[0] as f32, p[1] as f32))
                    .collect(),
                closed: path.closed,
            })
            .collect()
    })
}

/// A point in f64 for the parser and the arc conversion.
type Point = [f64; 2];

struct RawPath {
    points: Vec<Point>,
    closed: bool,
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
    current: Point,
    subpath_start: Point,
    out: Vec<RawPath>,
    current_path: Option<RawPath>,
    last_cubic_ctrl: Option<Point>,
    first_command: bool,
}

fn parse_f64(d: &str) -> Result<Vec<RawPath>, PathError> {
    let mut parser = Parser {
        bytes: d.as_bytes(),
        pos: 0,
        current: [0.0, 0.0],
        subpath_start: [0.0, 0.0],
        out: Vec::new(),
        current_path: None,
        last_cubic_ctrl: None,
        first_command: true,
    };
    parser.run()?;
    if parser.first_command {
        return Err(PathError);
    }
    parser.finish();
    Ok(parser.out)
}

impl Parser<'_> {
    fn skip_separators(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if b.is_ascii_whitespace() || b == b',' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_separators();
        self.bytes.get(self.pos).copied()
    }

    fn has_number(&mut self) -> bool {
        matches!(self.peek(), Some(b'-' | b'+' | b'.' | b'0'..=b'9'))
    }

    fn read_number(&mut self) -> Result<f64, PathError> {
        self.skip_separators();
        let start = self.pos;
        if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
            self.pos += 1;
        }
        let mut digits = false;
        while matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
            self.pos += 1;
            digits = true;
        }
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            while matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
                self.pos += 1;
                digits = true;
            }
        }
        if !digits {
            return Err(PathError);
        }
        if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
            let exponent_start = self.pos;
            self.pos += 1;
            if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let mut exponent_digits = false;
            while matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
                self.pos += 1;
                exponent_digits = true;
            }
            if !exponent_digits {
                self.pos = exponent_start;
            }
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|_| PathError)?;
        let value: f64 = text.parse().map_err(|_| PathError)?;
        if value.is_finite() {
            Ok(value)
        } else {
            Err(PathError)
        }
    }

    fn read_pair(&mut self) -> Result<Point, PathError> {
        let x = self.read_number()?;
        let y = self.read_number()?;
        Ok([x, y])
    }

    fn begin_path(&mut self, at: Point) {
        self.finish_current();
        self.current_path = Some(RawPath {
            points: vec![at],
            closed: false,
        });
    }

    fn finish_current(&mut self) {
        if let Some(path) = self.current_path.take()
            && (path.points.len() >= 2 || path.closed)
        {
            self.out.push(path);
        }
    }

    fn finish(&mut self) {
        self.finish_current();
    }

    fn ensure_open_path(&mut self) {
        let closed = self.current_path.as_ref().is_some_and(|path| path.closed);
        if closed {
            self.finish_current();
        }
        if self.current_path.is_none() {
            self.current_path = Some(RawPath {
                points: vec![self.current],
                closed: false,
            });
        }
    }

    fn push_point(&mut self, point: Point) {
        self.ensure_open_path();
        if let Some(path) = self.current_path.as_mut()
            && path.points.last() != Some(&point)
        {
            path.points.push(point);
        }
    }

    fn line_to(&mut self, point: Point) {
        self.push_point(point);
        self.current = point;
    }

    fn cubic_to(&mut self, c1: Point, c2: Point, end: Point) {
        let start = self.current;
        self.ensure_open_path();
        const STEPS: usize = 8;
        for step in 1..=STEPS {
            let t = step as f64 / STEPS as f64;
            let mt = 1.0 - t;
            let a = mt * mt * mt;
            let b = 3.0 * mt * mt * t;
            let c = 3.0 * mt * t * t;
            let e = t * t * t;
            let point = [
                a * start[0] + b * c1[0] + c * c2[0] + e * end[0],
                a * start[1] + b * c1[1] + c * c2[1] + e * end[1],
            ];
            if let Some(path) = self.current_path.as_mut() {
                path.points.push(point);
            }
        }
        self.current = end;
    }

    fn run(&mut self) -> Result<(), PathError> {
        let mut command: Option<u8> = None;
        loop {
            match self.peek() {
                None => break,
                Some(b) if b.is_ascii_alphabetic() => {
                    self.pos += 1;
                    command = Some(b);
                }
                Some(_) => {
                    if command.is_none() {
                        return Err(PathError);
                    }
                }
            }
            let Some(cmd) = command else {
                return Err(PathError);
            };
            let relative = cmd.is_ascii_lowercase();
            let upper = cmd.to_ascii_uppercase();
            if self.first_command && upper != b'M' {
                return Err(PathError);
            }
            self.first_command = false;
            match upper {
                b'M' => {
                    if !self.has_number() {
                        return Err(PathError);
                    }
                    let mut point = self.read_pair()?;
                    if relative {
                        point[0] += self.current[0];
                        point[1] += self.current[1];
                    }
                    self.begin_path(point);
                    self.current = point;
                    self.subpath_start = point;
                    self.last_cubic_ctrl = None;
                    while self.has_number() {
                        let mut next = self.read_pair()?;
                        if relative {
                            next[0] += self.current[0];
                            next[1] += self.current[1];
                        }
                        self.line_to(next);
                    }
                    command = Some(if relative { b'l' } else { b'L' });
                }
                b'L' => {
                    if !self.has_number() {
                        return Err(PathError);
                    }
                    while self.has_number() {
                        let mut point = self.read_pair()?;
                        if relative {
                            point[0] += self.current[0];
                            point[1] += self.current[1];
                        }
                        self.line_to(point);
                    }
                    self.last_cubic_ctrl = None;
                }
                b'H' => {
                    if !self.has_number() {
                        return Err(PathError);
                    }
                    while self.has_number() {
                        let x = self.read_number()?;
                        let point = [
                            if relative { self.current[0] + x } else { x },
                            self.current[1],
                        ];
                        self.line_to(point);
                    }
                    self.last_cubic_ctrl = None;
                }
                b'V' => {
                    if !self.has_number() {
                        return Err(PathError);
                    }
                    while self.has_number() {
                        let y = self.read_number()?;
                        let point = [
                            self.current[0],
                            if relative { self.current[1] + y } else { y },
                        ];
                        self.line_to(point);
                    }
                    self.last_cubic_ctrl = None;
                }
                b'C' => {
                    if !self.has_number() {
                        return Err(PathError);
                    }
                    while self.has_number() {
                        let mut c1 = self.read_pair()?;
                        let mut c2 = self.read_pair()?;
                        let mut end = self.read_pair()?;
                        if relative {
                            for point in [&mut c1, &mut c2, &mut end] {
                                point[0] += self.current[0];
                                point[1] += self.current[1];
                            }
                        }
                        self.cubic_to(c1, c2, end);
                        self.last_cubic_ctrl = Some(c2);
                    }
                }
                b'S' => {
                    if !self.has_number() {
                        return Err(PathError);
                    }
                    while self.has_number() {
                        let c1 = match self.last_cubic_ctrl {
                            Some(previous) => [
                                2.0 * self.current[0] - previous[0],
                                2.0 * self.current[1] - previous[1],
                            ],
                            None => self.current,
                        };
                        let mut c2 = self.read_pair()?;
                        let mut end = self.read_pair()?;
                        if relative {
                            c2[0] += self.current[0];
                            c2[1] += self.current[1];
                            end[0] += self.current[0];
                            end[1] += self.current[1];
                        }
                        self.cubic_to(c1, c2, end);
                        self.last_cubic_ctrl = Some(c2);
                    }
                }
                b'A' => {
                    if !self.has_number() {
                        return Err(PathError);
                    }
                    while self.has_number() {
                        let rx = self.read_number()?;
                        let ry = self.read_number()?;
                        let rotation = self.read_number()?;
                        let large_arc = self.read_number()? != 0.0;
                        let sweep = self.read_number()? != 0.0;
                        let mut end = self.read_pair()?;
                        if relative {
                            end[0] += self.current[0];
                            end[1] += self.current[1];
                        }
                        let start = self.current;
                        let cubics = arc_to_cubics(start, rx, ry, rotation, large_arc, sweep, end);
                        if cubics.is_empty() {
                            self.line_to(end);
                        } else {
                            for (c1, c2, to) in cubics {
                                self.cubic_to(c1, c2, to);
                            }
                        }
                        self.last_cubic_ctrl = None;
                    }
                }
                b'Z' => {
                    if let Some(path) = self.current_path.as_mut() {
                        path.closed = true;
                    }
                    self.finish_current();
                    self.current = self.subpath_start;
                    self.last_cubic_ctrl = None;
                    command = None;
                }
                _ => return Err(PathError),
            }
        }
        Ok(())
    }
}

/// Converts an SVG elliptical arc into cubic Bézier segments, as
/// `(control1, control2, end)`.
fn arc_to_cubics(
    start: Point,
    rx: f64,
    ry: f64,
    rotation_deg: f64,
    large_arc: bool,
    sweep: bool,
    end: Point,
) -> Vec<(Point, Point, Point)> {
    if (end[0] - start[0]).abs() < 1e-9 && (end[1] - start[1]).abs() < 1e-9 {
        return Vec::new();
    }
    let rx = rx.abs();
    let ry = ry.abs();
    if rx < 1e-9 || ry < 1e-9 {
        return Vec::new();
    }
    let phi = rotation_deg.to_radians();
    let (sin_phi, cos_phi) = phi.sin_cos();
    let dx = (start[0] - end[0]) / 2.0;
    let dy = (start[1] - end[1]) / 2.0;
    let x1p = cos_phi * dx + sin_phi * dy;
    let y1p = -sin_phi * dx + cos_phi * dy;

    let mut rx = rx;
    let mut ry = ry;
    let lambda = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lambda > 1.0 {
        let scale = lambda.sqrt();
        rx *= scale;
        ry *= scale;
    }

    let numerator = (rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p).max(0.0);
    let denominator = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let coefficient = if denominator > 0.0 {
        let sign = if large_arc != sweep { 1.0 } else { -1.0 };
        sign * (numerator / denominator).sqrt()
    } else {
        0.0
    };
    let cxp = coefficient * (rx * y1p / ry);
    let cyp = coefficient * (-ry * x1p / rx);
    let cx = cos_phi * cxp - sin_phi * cyp + (start[0] + end[0]) / 2.0;
    let cy = sin_phi * cxp + cos_phi * cyp + (start[1] + end[1]) / 2.0;

    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let start_angle = vector_angle(1.0, 0.0, ux, uy);
    let mut sweep_angle = vector_angle(ux, uy, vx, vy);
    if !sweep && sweep_angle > 0.0 {
        sweep_angle -= std::f64::consts::TAU;
    } else if sweep && sweep_angle < 0.0 {
        sweep_angle += std::f64::consts::TAU;
    }

    let segments = (sweep_angle.abs() / std::f64::consts::FRAC_PI_2).ceil();
    let count = if segments.is_finite() && segments >= 1.0 {
        segments as usize
    } else {
        1
    };
    let delta = sweep_angle / count as f64;
    let kappa = 4.0 / 3.0 * (delta / 4.0).tan();
    let map = |x: f64, y: f64| -> Point {
        let xr = rx * x;
        let yr = ry * y;
        [
            cos_phi * xr - sin_phi * yr + cx,
            sin_phi * xr + cos_phi * yr + cy,
        ]
    };
    let mut out = Vec::with_capacity(count);
    let mut angle = start_angle;
    for _ in 0..count {
        let next_angle = angle + delta;
        let (sin1, cos1) = angle.sin_cos();
        let (sin2, cos2) = next_angle.sin_cos();
        let p2 = map(cos2, sin2);
        let c1 = map(cos1 - kappa * sin1, sin1 + kappa * cos1);
        let c2 = map(cos2 + kappa * sin2, sin2 - kappa * cos2);
        out.push((c1, c2, p2));
        angle = next_angle;
    }
    out
}

fn vector_angle(ux: f64, uy: f64, vx: f64, vy: f64) -> f64 {
    let dot = ux * vx + uy * vy;
    let cross = ux * vy - uy * vx;
    cross.atan2(dot)
}

/// Paints flattened subpaths inside `rect`, mapped from a viewBox of `view`.
///
/// `stroke` is the width in viewBox units; `dash` is `[dash, gap]` in viewBox
/// units. When `fill` is true the subpaths are filled instead of stroked.
#[allow(clippy::too_many_arguments)]
pub fn paint(
    painter: &Painter,
    rect: Rect,
    view: [f32; 2],
    subpaths: &[Subpath],
    color: Color32,
    stroke: f32,
    dash: Option<[f32; 2]>,
    fill: bool,
) {
    if view[0] <= 0.0 || view[1] <= 0.0 {
        return;
    }
    let scale = (rect.width() / view[0]).min(rect.height() / view[1]);
    if !scale.is_finite() || scale <= 0.0 {
        return;
    }
    let offset = rect.center() - Vec2::new(view[0] * scale, view[1] * scale) * 0.5;
    let map = |p: Pos2| Pos2::new(offset.x + p.x * scale, offset.y + p.y * scale);
    let stroke_width = stroke * scale;
    for subpath in subpaths {
        if subpath.points.len() < 2 {
            continue;
        }
        let points: Vec<Pos2> = subpath.points.iter().map(|&p| map(p)).collect();
        if fill {
            let center =
                points.iter().fold(Vec2::ZERO, |acc, p| acc + p.to_vec2()) / points.len() as f32;
            let center = Pos2::new(center.x, center.y);
            let count = points.len();
            for i in 0..count {
                let a = points[i];
                let b = points[(i + 1) % count];
                if (a - b).length_sq() < 1e-9 {
                    continue;
                }
                painter.add(Shape::convex_polygon(
                    vec![center, a, b],
                    color,
                    Stroke::NONE,
                ));
            }
        } else if let Some([dash_len, gap_len]) = dash {
            let dash_len = (dash_len * scale).max(0.5);
            let gap_len = (gap_len * scale).max(0.5);
            let mut line = points.clone();
            if subpath.closed && line.len() > 1 {
                line.push(points[0]);
            }
            painter.extend(Shape::dashed_line(
                &line,
                Stroke::new(stroke_width, color),
                dash_len,
                gap_len,
            ));
        } else if subpath.closed {
            painter.add(Shape::closed_line(points, Stroke::new(stroke_width, color)));
        } else {
            painter.add(Shape::line(points, Stroke::new(stroke_width, color)));
        }
    }
}

/// Paints a rounded rectangle part with the same stroke and fill rules.
#[allow(clippy::too_many_arguments)]
pub fn paint_rect(
    painter: &Painter,
    rect: Rect,
    view: [f32; 2],
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    rx: f32,
    color: Color32,
    stroke: f32,
    fill: bool,
) {
    if view[0] <= 0.0 || view[1] <= 0.0 {
        return;
    }
    let scale = (rect.width() / view[0]).min(rect.height() / view[1]);
    if !scale.is_finite() || scale <= 0.0 {
        return;
    }
    let offset = rect.center() - Vec2::new(view[0] * scale, view[1] * scale) * 0.5;
    let target = Rect::from_min_size(
        Pos2::new(offset.x + x * scale, offset.y + y * scale),
        Vec2::new(w * scale, h * scale),
    );
    let radius = (rx * scale).round().max(0.0) as u8;
    if fill {
        painter.rect_filled(target, radius, color);
    } else {
        painter.rect_stroke(
            target,
            radius,
            Stroke::new(stroke * scale, color),
            StrokeKind::Middle,
        );
    }
}

/// Paints a circle part with the same stroke and fill rules.
#[allow(clippy::too_many_arguments)]
pub fn paint_circle(
    painter: &Painter,
    rect: Rect,
    view: [f32; 2],
    cx: f32,
    cy: f32,
    r: f32,
    color: Color32,
    stroke: f32,
    fill: bool,
) {
    if view[0] <= 0.0 || view[1] <= 0.0 {
        return;
    }
    let scale = (rect.width() / view[0]).min(rect.height() / view[1]);
    if !scale.is_finite() || scale <= 0.0 {
        return;
    }
    let offset = rect.center() - Vec2::new(view[0] * scale, view[1] * scale) * 0.5;
    let center = Pos2::new(offset.x + cx * scale, offset.y + cy * scale);
    let radius = (r * scale).max(0.0);
    if fill {
        painter.circle_filled(center, radius, color);
    } else {
        painter.circle_stroke(center, radius, Stroke::new(stroke * scale, color));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(subpaths: &[Subpath]) -> Option<Rect> {
        let mut iter = subpaths.iter().flat_map(|s| s.points.iter().copied());
        let first = iter.next()?;
        let mut rect = Rect::from_min_max(first, first);
        for p in iter {
            rect = rect.union(Rect::from_min_max(p, p));
        }
        Some(rect)
    }

    #[test]
    fn relative_and_implicit_commands_are_read() {
        let paths = parse("M2 2l4 0 0 4h-4z").unwrap();
        assert_eq!(paths.len(), 1);
        assert!(paths[0].closed);
        let b = bounds(&paths).unwrap();
        assert_eq!((b.min, b.max), (Pos2::new(2.0, 2.0), Pos2::new(6.0, 6.0)));
    }

    #[test]
    fn arcs_become_curves_inside_their_circle() {
        let paths = parse("M4 12a8 8 0 1 0 16 0a8 8 0 1 0-16 0z").unwrap();
        let b = bounds(&paths).unwrap();
        assert!((b.min.x - 4.0).abs() < 0.2, "{b:?}");
        assert!((b.max.x - 20.0).abs() < 0.2, "{b:?}");
        assert!((b.min.y - 4.0).abs() < 0.2, "{b:?}");
        assert!((b.max.y - 20.0).abs() < 0.2, "{b:?}");
    }

    #[test]
    fn smooth_and_cubic_commands_are_read() {
        let paths = parse("M4 19C7 8 17 8 20 19S15 26 10 22Z").unwrap();
        assert_eq!(paths.len(), 1);
        assert!(paths[0].closed);
        let b = bounds(&paths).unwrap();
        assert!(b.min.x >= 3.0 && b.max.x <= 22.0, "{b:?}");
    }

    #[test]
    fn malformed_paths_are_errors_not_panics() {
        for bad in [
            "",
            "L 2 3",
            "M",
            "M 2",
            "M 2 3 L",
            "M 2 3 Q 4 5 6 7",
            "M 2 3 X 4 5",
            "M 2 3 l 4",
            "M 2 3 z 4 5",
            "M 2 3 C 1 2",
        ] {
            assert_eq!(parse(bad), Err(PathError), "{bad:?}");
        }
    }
}
