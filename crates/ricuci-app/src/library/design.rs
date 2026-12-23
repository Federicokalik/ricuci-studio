// SPDX-License-Identifier: AGPL-3.0-or-later

//! Designs of the Library: what a file is, how it is summarised and how the
//! saved index is read and written as untrusted data (ADR 0026).

use std::collections::HashSet;
use std::path::Path;

use ricuci_doc::stats::{ThreadUse, stats};
use ricuci_doc::{FALLBACK_PALETTE, MachineDesign, StitchCache};
use ricuci_formats::Format;
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};

use crate::mesh::{self, SegmentKind};

/// Largest design file read, bytes.
pub const MAX_DESIGN_BYTES: u64 = 64 * 1024 * 1024;
/// Side of a thumbnail, pixels.
pub const THUMB_SIDE: usize = 48;
/// Largest saved index read, bytes.
pub(super) const MAX_INDEX_BYTES: usize = 32 * 1024 * 1024;
/// Most unread entries kept as they are.
pub(super) const MAX_KEPT: usize = 1000;
/// Longest stored path or name, bytes.
const MAX_TEXT_BYTES: usize = 4096;
/// Largest design side kept in the index, mm.
const MAX_SIZE_MM: f64 = 100_000.0;
/// Most stitches kept in an index entry.
const MAX_STITCHES: usize = 100_000_000;
/// Most colours kept in an index entry.
const MAX_COLORS: usize = 4096;

/// A design format: the native `.ric` file or one of the machine formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DesignFormat {
    /// Native Ricuci document.
    Native,
    /// Machine format.
    Machine(Format),
}

impl DesignFormat {
    /// Extension, lower case, without the dot.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Native => "ric",
            Self::Machine(format) => format.extension(),
        }
    }

    /// Parses an extension (with or without dot, any case).
    #[must_use]
    pub fn from_extension(ext: &str) -> Option<Self> {
        let ext = ext.rsplit_once('.').map_or(ext, |(_, e)| e);
        if ext.eq_ignore_ascii_case("ric") {
            Some(Self::Native)
        } else {
            Format::from_name(ext).map(Self::Machine)
        }
    }
}

/// A small preview of a design drawn from its stitches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thumbnail {
    /// Width, pixels.
    pub width: u16,
    /// Height, pixels.
    pub height: u16,
    /// RGBA bytes, `width * height * 4`.
    pub rgba: Vec<u8>,
}

/// A design in the Library.
#[derive(Clone, Debug, PartialEq)]
pub struct DesignEntry {
    /// Stable id: the path on the desktop, a key in the browser.
    pub id: String,
    /// Name shown, without the extension.
    pub name: String,
    /// File name with the extension.
    pub file_name: String,
    /// Root folder the file was found in, or empty in the browser.
    pub folder: String,
    /// Full path on the desktop; `None` in the browser.
    pub path: Option<String>,
    /// Format.
    pub format: DesignFormat,
    /// Width and height, mm.
    pub size_mm: [f64; 2],
    /// Stitches.
    pub stitches: usize,
    /// Distinct thread colours, `0xRRGGBB`, in sewing order.
    pub colors: Vec<u32>,
    /// Size of the file, bytes.
    pub file_bytes: u64,
    /// Last modification, nanoseconds since the Unix epoch.
    pub modified: u64,
    /// The design fits at least one hoop of the user's machines, measured
    /// when the scan ran (security review 1, m6).
    pub fits_machines: bool,
    /// Small preview.
    pub thumbnail: Option<Thumbnail>,
}

impl DesignEntry {
    /// Width and height as the interface writes them.
    #[must_use]
    pub fn size_text(&self) -> String {
        format!(
            "{} × {} mm",
            crate::format::length(self.size_mm[0]),
            crate::format::length(self.size_mm[1])
        )
    }
}

/// The summary of a parsed design.
struct Summary {
    size_mm: [f64; 2],
    stitches: usize,
    colors: Vec<u32>,
    thumbnail: Thumbnail,
}

/// File name without its extension.
#[must_use]
pub(super) fn display_name(file_name: &str) -> String {
    match file_name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_owned(),
        _ => file_name.to_owned(),
    }
}

/// The format of a scan candidate from its extension and signature.
pub(super) fn format_for(file_name: &str, bytes: &[u8]) -> Option<DesignFormat> {
    let ext = file_name.rsplit_once('.').map_or(file_name, |(_, e)| e);
    if ext.eq_ignore_ascii_case("ric") {
        return Some(DesignFormat::Native);
    }
    let by_ext = Format::from_name(ext);
    let detected = ricuci_formats::detect(bytes);
    match (by_ext, detected) {
        (Some(ext_fmt), Some(sig))
            if ext_fmt == sig || (ext_fmt == Format::Pes && sig == Format::Pec) =>
        {
            Some(DesignFormat::Machine(ext_fmt))
        }
        (Some(ext_fmt), _) => Some(DesignFormat::Machine(ext_fmt)),
        (None, Some(sig)) => Some(DesignFormat::Machine(sig)),
        (None, None) => None,
    }
}

/// Reads `bytes` as a machine design of `format`.
pub(super) fn parse_machine(format: DesignFormat, bytes: &[u8]) -> Option<MachineDesign> {
    match format {
        DesignFormat::Native => {
            let document = ricuci_doc::native::load(bytes).ok()?;
            let mut cache = StitchCache::new();
            Some(document.to_machine(&mut cache).design)
        }
        DesignFormat::Machine(format) => ricuci_formats::read(format, bytes).ok(),
    }
}

fn summarize(design: &MachineDesign) -> Summary {
    let counts = stats(design, &ThreadUse::default());
    let mut colors = Vec::new();
    for (index, block) in counts.blocks.iter().enumerate() {
        if block.stitches == 0 {
            continue;
        }
        let rgb = block.thread.as_ref().map_or_else(
            || FALLBACK_PALETTE[index % FALLBACK_PALETTE.len()],
            |thread| thread.rgb & 0x00FF_FFFF,
        );
        if !colors.contains(&rgb) {
            colors.push(rgb);
        }
    }
    Summary {
        size_mm: counts.size_mm,
        stitches: counts.stitches,
        colors,
        thumbnail: thumbnail_from_design(design),
    }
}

/// Whether a design of `size_mm` fits a hoop of `width_mm` × `height_mm`,
/// as it is or turned by 90°.
#[must_use]
pub fn fits_hoop_mm(size_mm: [f64; 2], width_mm: f64, height_mm: f64) -> bool {
    if !size_mm[0].is_finite()
        || !size_mm[1].is_finite()
        || !width_mm.is_finite()
        || !height_mm.is_finite()
        || width_mm <= 0.0
        || height_mm <= 0.0
    {
        return false;
    }
    let [w, h] = size_mm;
    let epsilon = 1e-6;
    (w <= width_mm + epsilon && h <= height_mm + epsilon)
        || (w <= height_mm + epsilon && h <= width_mm + epsilon)
}

/// Whether a design fits at least one of the hoops.
pub(super) fn fits_any_hoop(size_mm: [f64; 2], hoops: &[(f64, f64)]) -> bool {
    hoops
        .iter()
        .any(|&(width, height)| fits_hoop_mm(size_mm, width, height))
}

/// Whether `path` is strictly below one of the configured `folders`,
/// comparing whole components and refusing `..` (security review 1, m4).
#[must_use]
pub(super) fn path_under_folders(path: &str, folders: &[String]) -> bool {
    let path = Path::new(path);
    if path.components().any(|component| {
        matches!(
            component,
            std::path::Component::ParentDir | std::path::Component::CurDir
        )
    }) {
        return false;
    }
    folders.iter().any(|folder| {
        let folder = folder.trim();
        if folder.is_empty() {
            return false;
        }
        let root = Path::new(folder);
        path != root && path.starts_with(root)
    })
}

/// A unique id for a design added in the browser: SHA-256 of its bytes, the
/// time and a counter (security review 1, M2).
#[cfg(any(target_arch = "wasm32", test))]
#[must_use]
pub(super) fn unique_browser_id(bytes: &[u8], time_ms: f64, counter: u64) -> String {
    use std::fmt::Write as _;

    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.update(time_ms.to_bits().to_le_bytes());
    hasher.update(counter.to_le_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(66);
    out.push_str("b-");
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// The largest legacy `b-N` id among the entries and the kept values.
#[cfg(any(target_arch = "wasm32", test))]
pub(super) fn max_legacy_id(entries: &[DesignEntry], kept: &[Value]) -> u64 {
    fn from_id(id: &str) -> Option<u64> {
        let rest = id.strip_prefix("b-")?;
        if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        rest.parse().ok()
    }
    fn visit(value: &Value, max: &mut u64) {
        match value {
            Value::Object(map) => {
                if let Some(Value::String(id)) = map.get("id")
                    && let Some(n) = from_id(id)
                {
                    *max = (*max).max(n);
                }
                for value in map.values() {
                    visit(value, max);
                }
            }
            Value::Array(list) => {
                for value in list {
                    visit(value, max);
                }
            }
            _ => {}
        }
    }
    let mut max = 0u64;
    for entry in entries {
        if let Some(n) = from_id(&entry.id) {
            max = max.max(n);
        }
    }
    for value in kept {
        visit(value, &mut max);
    }
    max
}

/// File name of the thumbnail of `id`.
pub(super) fn thumb_file_name(id: &str) -> String {
    let digest = Sha256::digest(id.as_bytes());
    let mut out = String::with_capacity(69);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out.push_str(".rgba");
    out
}

/// Reads a thumbnail file of [`THUMB_SIDE`] square RGBA pixels.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn read_thumb_file(path: &Path) -> Option<Thumbnail> {
    let expected = (THUMB_SIDE * THUMB_SIDE * 4) as u64;
    let rgba = super::fs::read_regular_bounded(path, expected)?;
    (rgba.len() as u64 == expected).then_some(Thumbnail {
        width: THUMB_SIDE as u16,
        height: THUMB_SIDE as u16,
        rgba,
    })
}

/// Builds an entry from the file bytes, writing its thumbnail in `thumb_dir`.
#[allow(clippy::too_many_arguments)]
pub(super) fn entry_from_bytes(
    id: &str,
    file_name: &str,
    folder: &str,
    path: Option<&str>,
    bytes: &[u8],
    file_bytes: u64,
    modified: u64,
    thumb_dir: Option<&Path>,
) -> Option<DesignEntry> {
    let format = format_for(file_name, bytes)?;
    let design = parse_machine(format, bytes)?;
    let summary = summarize(&design);
    if let Some(dir) = thumb_dir {
        let _ = write_thumb(dir, &thumb_file_name(id), &summary.thumbnail);
    }
    Some(DesignEntry {
        id: id.to_owned(),
        name: display_name(file_name),
        file_name: file_name.to_owned(),
        folder: folder.to_owned(),
        path: path.map(str::to_owned),
        format,
        size_mm: summary.size_mm,
        stitches: summary.stitches,
        colors: summary.colors,
        file_bytes,
        modified,
        fits_machines: false,
        thumbnail: Some(summary.thumbnail),
    })
}

/// Writes a thumbnail file atomically, creating the folder if needed.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn write_thumb(dir: &Path, file: &str, thumb: &Thumbnail) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    crate::files::write_atomic(&dir.join(file), &thumb.rgba).is_ok()
}

/// Thumbnail files are not written in the browser.
#[cfg(target_arch = "wasm32")]
pub(super) fn write_thumb(_dir: &Path, _file: &str, _thumb: &Thumbnail) -> bool {
    false
}

/// The thumbnail drawn from the stitches of `design`.
fn thumbnail_from_design(design: &MachineDesign) -> Thumbnail {
    let side = THUMB_SIDE;
    let mut rgba = vec![0u8; side * side * 4];
    let mesh = mesh::build(design);
    let Some(bounds) = mesh.bounds_mm else {
        return Thumbnail {
            width: side as u16,
            height: side as u16,
            rgba,
        };
    };
    let min_x = f64::from(bounds[0]);
    let min_y = f64::from(bounds[1]);
    let max_x = f64::from(bounds[2]);
    let max_y = f64::from(bounds[3]);
    let width = (max_x - min_x).max(0.0);
    let height = (max_y - min_y).max(0.0);
    let pad = 2.0_f64;
    let avail = f64::from(side as u16) - 2.0 * pad;
    let scale_x = if width > 1e-9 {
        avail / width
    } else {
        f64::INFINITY
    };
    let scale_y = if height > 1e-9 {
        avail / height
    } else {
        f64::INFINITY
    };
    let scale = scale_x.min(scale_y);
    let scale = if scale.is_finite() { scale } else { 1.0 };
    let drawn_w = width * scale;
    let drawn_h = height * scale;
    let ox = pad + (avail - drawn_w) * 0.5;
    let oy = pad + (avail - drawn_h) * 0.5;
    let map = |x: f64, y: f64| -> (i32, i32) {
        let px = ox + (x - min_x) * scale;
        let py = oy + (max_y - y) * scale;
        (
            px.round().clamp(0.0, f64::from(side as u16 - 1)) as i32,
            py.round().clamp(0.0, f64::from(side as u16 - 1)) as i32,
        )
    };
    let mut any = false;
    for instance in &mesh.instances {
        if instance.kind != SegmentKind::Stitch {
            continue;
        }
        any = true;
        let (x0, y0) = map(f64::from(instance.a[0]), f64::from(instance.a[1]));
        let (x1, y1) = map(f64::from(instance.b[0]), f64::from(instance.b[1]));
        draw_line(
            &mut rgba,
            side,
            x0,
            y0,
            x1,
            y1,
            [instance.rgba[0], instance.rgba[1], instance.rgba[2], 255],
        );
    }
    if !any {
        // A design of single stitches has no segment: draw its needle points.
        let fallback = design
            .threads
            .first()
            .map_or(FALLBACK_PALETTE[0], |t| t.rgb & 0x00FF_FFFF);
        let color = [
            ((fallback >> 16) & 0xFF) as u8,
            ((fallback >> 8) & 0xFF) as u8,
            (fallback & 0xFF) as u8,
            255,
        ];
        for record in &design.records {
            if record.command != ricuci_doc::machine::Command::Stitch {
                continue;
            }
            let (x, y) = map(record.x / 10.0, -record.y / 10.0);
            set_pixel(&mut rgba, side, x, y, color);
        }
    }
    Thumbnail {
        width: side as u16,
        height: side as u16,
        rgba,
    }
}

fn set_pixel(rgba: &mut [u8], side: usize, x: i32, y: i32, color: [u8; 4]) {
    if x < 0 || y < 0 {
        return;
    }
    let (x, y) = (x as usize, y as usize);
    if x >= side || y >= side {
        return;
    }
    let at = (y * side + x) * 4;
    if let Some(pixel) = rgba.get_mut(at..at + 4) {
        pixel.copy_from_slice(&color);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_line(
    rgba: &mut [u8],
    side: usize,
    mut x0: i32,
    mut y0: i32,
    x1: i32,
    y1: i32,
    color: [u8; 4],
) {
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    loop {
        set_pixel(rgba, side, x0, y0, color);
        if x0 == x1 && y0 == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x0 += sx;
        }
        if e2 <= dx {
            err += dx;
            y0 += sy;
        }
    }
}

/// What is read from the saved index.
pub(super) struct IndexData {
    pub(super) entries: Vec<DesignEntry>,
    pub(super) kept: Vec<Value>,
    pub(super) extra: Map<String, Value>,
}

fn parse_size_mm(value: &Value) -> Option<[f64; 2]> {
    let list = value.as_array()?;
    if list.len() != 2 {
        return None;
    }
    let a = list[0].as_f64()?;
    let b = list[1].as_f64()?;
    if !a.is_finite() || !b.is_finite() || a < 0.0 || b < 0.0 || a > MAX_SIZE_MM || b > MAX_SIZE_MM
    {
        return None;
    }
    Some([a, b])
}

fn parse_text(value: &Value, allow_empty: bool) -> Option<String> {
    let text = value.as_str()?;
    if text.len() > MAX_TEXT_BYTES || (!allow_empty && text.is_empty()) {
        return None;
    }
    Some(text.to_owned())
}

fn parse_entry(value: &Value, folders: Option<&[String]>) -> Option<DesignEntry> {
    let object = value.as_object()?;
    let id = parse_text(object.get("id")?, false)?;
    let name = parse_text(object.get("name")?, true)?;
    let file_name = parse_text(object.get("file_name")?, false)?;
    let folder = parse_text(object.get("folder")?, true)?;
    let stored_path = object
        .get("path")
        .and_then(Value::as_str)
        .and_then(|p| (p.len() <= MAX_TEXT_BYTES).then(|| p.to_owned()));
    let path = match folders {
        Some(folders) => {
            let stored = stored_path.as_deref()?;
            if stored != id || !path_under_folders(stored, folders) {
                return None;
            }
            Some(stored.to_owned())
        }
        None => None,
    };
    let format = object
        .get("format")
        .and_then(Value::as_str)
        .and_then(DesignFormat::from_extension)?;
    let size_mm = parse_size_mm(object.get("size_mm")?)?;
    let stitches = usize::try_from(object.get("stitches")?.as_u64()?).ok()?;
    if stitches > MAX_STITCHES {
        return None;
    }
    let colors_value = object.get("colors")?.as_array()?;
    if colors_value.len() > MAX_COLORS {
        return None;
    }
    let mut colors = Vec::with_capacity(colors_value.len());
    for color in colors_value {
        let rgb = color.as_u64()?;
        if rgb > 0x00FF_FFFF {
            return None;
        }
        colors.push(rgb as u32);
    }
    let file_bytes = object.get("file_bytes")?.as_u64()?;
    if file_bytes > MAX_DESIGN_BYTES {
        return None;
    }
    let modified = object.get("modified")?.as_u64()?;
    let fits_machines = object
        .get("fits_machines")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Some(DesignEntry {
        id,
        name,
        file_name,
        folder,
        path,
        format,
        size_mm,
        stitches,
        colors,
        file_bytes,
        modified,
        fits_machines,
        thumbnail: None,
    })
}

/// Reads the saved index; `None` when the text is not an index at all.
/// On the desktop `folders` are the configured folders: an entry whose path
/// is not below one of them stays in `kept`. Thumbnails are not read here:
/// they are loaded on first view or by the scan thread.
pub(super) fn decode_index(text: &str, folders: Option<&[String]>) -> Option<IndexData> {
    let Value::Object(mut map) = serde_json::from_str::<Value>(text).ok()? else {
        return None;
    };
    let entries_values = match map.remove("entries") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(list)) => list,
        Some(_) => return None,
    };
    map.remove("version");
    let mut data = IndexData {
        entries: Vec::new(),
        kept: Vec::new(),
        extra: map,
    };
    let mut seen: HashSet<String> = HashSet::new();
    for value in entries_values {
        let parsed = parse_entry(&value, folders).filter(|entry| {
            data.entries.len() < super::MAX_SCAN_FILES && seen.insert(entry.id.clone())
        });
        match parsed {
            Some(entry) => data.entries.push(entry),
            None if data.kept.len() < MAX_KEPT => data.kept.push(value),
            None => {}
        }
    }
    Some(data)
}

/// Encodes the index. `with_thumb_files` writes the thumbnail file name for
/// desktop entries; the browser keeps thumbnails in its own store.
pub(super) fn encode_index(
    entries: &[DesignEntry],
    kept: &[Value],
    extra: &Map<String, Value>,
    with_thumb_files: bool,
) -> Option<String> {
    let mut map = Map::new();
    map.insert("version".into(), 1u64.into());
    let mut list = Vec::with_capacity(entries.len() + kept.len());
    for entry in entries {
        let mut o = Map::new();
        o.insert("id".into(), entry.id.clone().into());
        o.insert("name".into(), entry.name.clone().into());
        o.insert("file_name".into(), entry.file_name.clone().into());
        o.insert("folder".into(), entry.folder.clone().into());
        if let Some(path) = &entry.path {
            o.insert("path".into(), path.clone().into());
        }
        o.insert("format".into(), entry.format.extension().into());
        let size = entry.size_mm;
        o.insert(
            "size_mm".into(),
            Value::Array(vec![size[0].into(), size[1].into()]),
        );
        o.insert(
            "stitches".into(),
            u64::try_from(entry.stitches).ok()?.into(),
        );
        let colors: Vec<Value> = entry.colors.iter().map(|c| u64::from(*c).into()).collect();
        o.insert("colors".into(), Value::Array(colors));
        o.insert("file_bytes".into(), entry.file_bytes.into());
        o.insert("modified".into(), entry.modified.into());
        o.insert("fits_machines".into(), entry.fits_machines.into());
        if with_thumb_files && let Some(thumb) = &entry.thumbnail {
            o.insert("thumb".into(), thumb_file_name(&entry.id).into());
            o.insert("thumb_w".into(), u64::from(thumb.width).into());
            o.insert("thumb_h".into(), u64::from(thumb.height).into());
        }
        list.push(Value::Object(o));
    }
    list.extend(kept.iter().cloned());
    map.insert("entries".into(), Value::Array(list));
    for (key, value) in extra {
        if !map.contains_key(key) {
            map.insert(key.clone(), value.clone());
        }
    }
    serde_json::to_string(&Value::Object(map)).ok()
}
