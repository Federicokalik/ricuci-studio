<!-- English translation of ../01-ARCHITETTURA.md. The Italian file is the reference. -->

# 01 — Architecture

Written in P0, completed in P1 with the first skeleton. Every structural choice refers to its ADR.

## Overview

```mermaid
flowchart LR
  U[User] --> APP[ricuci-app<br/>egui + eframe]
  APP --> DOC[ricuci-doc<br/>model and commands]
  DOC --> ST[ricuci-stitch<br/>stitch engine]
  ST --> G[ricuci-geom<br/>geometry]
  DOC --> G
  APP --> F[ricuci-formats<br/>13 readers, 10 writers]
  F --> DOC
  APP -.->|only by choice| AI[AI provider<br/>Plus, own key, local]
  APP -.->|desktop only| MCP[MCP server]
```

The same code runs in two ways (ADR 0003):

- **Desktop**: native binary (`eframe::run_native`), wgpu renderer.
- **Web**: `wasm32-unknown-unknown`, `eframe::WebRunner` on a canvas, WebGPU with WebGL as fallback. Static page served by trunk.

## Components

| Component | Path | Responsibility | Depends on |
|---|---|---|---|
| `ricuci-geom` | `crates/ricuci-geom/` | `Vec2`, polylines, Bézier, flattening, offset, intersections; then booleans (P6) | `std` only |
| `ricuci-stitch` | `crates/ricuci-stitch/` | Running stitch, satin column, fill, tie-offs, travel, quantization (`spec/DIRETTIVE-MOTORE.md`, internal document, not published) | `ricuci-geom`, `std` only |
| `ricuci-formats` | `crates/ricuci-formats/` | Reading and writing of machine formats, including PES v11 | `ricuci-doc` (design types) |
| `ricuci-text` | `crates/ricuci-text/` | Fonts as untrusted data (6 included, OFL), glyph outlines, kerning, line, arc and monogram; lists of font libraries and fingerprints (P7) | `ricuci-geom`, `skrifa`, `sha1`, `sha2`, `serde_json` |
| `ricuci-doc` | `crates/ricuci-doc/` | Document model: objects, parameters, threads, hoop; commands with Undo; stitch generation | `ricuci-geom`, `ricuci-stitch`, `ricuci-text` |
| `ricuci-app` | `crates/ricuci-app/` | Interface: hoop, tools, panels, views, i18n, settings; the only crate that uses the network (online fonts, ADR 0021) | all core crates, egui, eframe, rfd, ureq (desktop) |
| `xtask` | `xtask/` | Gate, wasm build, smoke tests, golden regeneration, clean-room check | development tools only |

## Versions (ADR 0009)

Pinned in P1 in the root `Cargo.toml` and in `Cargo.lock`.

| Component | Version |
|---|---|
| Rust (`rust-toolchain.toml`) | 1.99.1, with the `wasm32-unknown-unknown` target |
| eframe, egui, egui-wgpu, egui_kittest | 0.38.0 |
| wgpu (from egui-wgpu) | 30.0.2 |
| accesskit | 0.25.2 |
| wasm-bindgen (downloaded by trunk) | 0.2.130 |
| serde, serde_json | 1.0.230, 1.0.157 (`float_roundtrip`), from P5 for the `.ric` file (ADR 0014) |
| trunk, cargo-deny, gitleaks (tools) | 0.22.2, 0.20.2, 8.30.1 |

## Boundaries

The gate (`cargo xtask gate`) checks the dependencies (`boundaries`), the wasm build of the core crates, and the clean room (`clean-room`). Two rules are checked in review: no I/O in the core crates, no algorithms in `ricuci-app` (ADR 0002, ADR 0004).

- `ricuci-geom` and `ricuci-stitch` have no external dependencies.
- No core crate depends on egui, eframe, wgpu or winit.
- Every core crate compiles for `wasm32-unknown-unknown`.
- The core crates do no I/O: they receive bytes and values, and return bytes and values.
- `ricuci-app` contains no stitch or format algorithms.
- No file in the repository comes from the dirty room (ADR 0002).

## Stitch engine (P2)

- **API** (`crates/ricuci-stitch/src/lib.rs`):
  - functions: `running`, `satin_line` and `fill`;
  - parameters: `RunningParams`, `SatinParams` and `FillParams`, with the defaults of fabric profile 0;
  - result: `Result<Vec<StitchPoint>, StitchError>`.
- **Sequence of each object**: jump to the entry, entry stitch, start tie-off, stitches, end tie-off.
- **Geometry** (`crates/ricuci-geom/`):
  - types: `Vec2`, `Path`, `Seg` and `Region`;
  - Bézier flattening with greedy reduction (deviation ≤ 1.1 × tolerance);
  - polylines, offsets of convex polygons, intersections;
  - `sin_cos_deg`.
- **Units**:
  - in the model, mm as `f64`, y up;
  - on output, integer tenths of a mm, y down;
  - the conversion happens only in `StitchPoint::from_mm`.
- **Determinism**: only exact IEEE operations (ADR 0010).
  - Reference hashes for the 15 cases in `tests/determinism.rs`.
  - The hashes are equal on native Windows and on wasm.
- **Input limits**, checked before generating (error `TooLarge` or `InvalidParameter`):
  - minimum step `MIN_STEP_MM` (0.1);
  - minimum tolerance `MIN_TOLERANCE_MM` (0.01);
  - coordinates within `MAX_COORDINATE_MM` (2,000);
  - at most `MAX_STITCHES` estimated stitches (1,000,000).
- **Tests**:
  - integration tests on the samples in `samples/pe11/` (internal, not published), with the stitch block reader in `tests/common/`;
  - `cargo xtask preview` shows Ricuci's stitches next to those of the samples.
- **First release**:
  - convex regions without holes; concave ones give `ConcaveRegion` (P6);
  - satin only along a line.

## Machine formats (P3)

- **API** (`crates/ricuci-formats/src/lib.rs`):
  - `Format`, with 13 readable formats (`READABLE`) and 10 writable ones (`WRITABLE`); `Format::from_name` accepts the file extension or the file name;
  - `detect(&[u8])` recognizes VIP, ZHS, PEC, PES and VP3 from their signature;
  - `read(Format, &[u8]) -> Result<MachineDesign, ReadError>`;
  - `write(Format, &MachineDesign, &WriteOptions) -> Result<Written, WriteError>`; `Written` carries the bytes and the warnings (`WarningCode`);
  - `hoops`: hoop catalog by brand, size check; `geometry`: `center` and `translate`.
- **Machine design** (`ricuci-doc::machine`, ADR 0011): `MachineDesign` with records, threads, hoop and design texts. Coordinates are `f64` in 0.1 mm, y down: VP3 and PCS are finer than 0.1 mm. The writers quantize.
- **Oracle** (ADR 0005, ADR 0011): the TS converter v0.4.0, commit `34f4a49`. `cargo xtask golden` writes the golden files to `crates/ricuci-formats/tests/golden/`. The tests compare every read (records, threads, hoop, extension) and every write (bytes and warnings).
  - The intended deviations are in `tests/common/mod.rs` (`EXCEPTIONS`), each with its reason.
- **PES v11**: header, design texts and threads from the spec (`src/pes_v11.rs`); the TS v0.4.0 does not read them.
- **TS semantics reproduced** in `src/binary.rs`: 32-bit integers, Python rounding, `float32`, end of data as `Option`.
- **Untrusted input**: a reader does not panic and does not allocate more than the input justifies. `tests/robustness.rs` tries prefixes and mutations of every file in the corpus.
- **Determinism**: only exact IEEE operations (ADR 0010 extended to formats); no clock, the JEF date comes from `WriteOptions::date`.
- **Third-party code**: many modules derive from pyembroidery (MIT), and the VIP table from libembroidery (zlib); `NOTICE` keeps the notes.
- **Tools**: `cargo xtask convert <in> <out>` and `cargo xtask preview-formats`.

## Preview and files (P4)

- **Stitch mesh** (`crates/ricuci-app/src/mesh.rs`, ADR 0012): one `SegmentInstance` of 24 bytes per segment, in mm as `f32` with y up. It is the only place where the preview converts machine records. It is built once per design; an FNV hash in the tests keeps it deterministic.
- **Renderer** (`src/render/`): a wgpu callback inside egui's render pass.
  - The vertex shader expands each instance into 12 vertices: segment and dot in the Stitches view, shadow and thread in the Realistic view.
  - The instance buffer goes to the GPU only when the design generation changes; on each frame, a 64-byte uniform changes.
  - Only WebGL2 features: the same shader on desktop, WebGPU and WebGL.
- **Views** (`src/view.rs`): Realistic (0.40 mm thread with volume, twist, ends and shadow), Stitches (line, needle points, dashed jumps), Outlines (thin path; from P5, the outlines of objects). Keys 1, 2, 3.
- **Open design** (`src/document.rs`): `LoadedDesign` with the design read, the mesh, the hoop and the offset that centers it. `open` and `save` work on bytes; the format comes from the extension, then from the signature.
- **Files** (`src/files.rs`): `rfd` dialogs (a thread on desktop, `spawn_local` in the browser), drag and drop, direct download in the browser, atomic write on desktop. Events reach the app through a channel.
- **Camera** (`src/camera.rs`): zoom from 10% to 6400%. Zoom steps and "Fit" are animated in 0.18 s, with the point under the pointer staying still; with egui's `animation_time` set to zero, zoom is immediate.
- **Measurement** (`src/frame_stats.rs`, `src/bench.rs`): counter in development mode (`--dev`, `?dev`, debug build) and automatic measurement (`--bench [file]`, `?bench`, `cargo xtask bench`).

## Editor (P5)

- **Document** (`crates/ricuci-doc`, ADR 0013): `Document` with the objects in stitching order. An object is either a shape (Auto, Curve and Corner nodes, and point parameters) or a stitch block imported from a machine file.
- **Commands and Undo**: an `enum Command`; each command returns its inverse and touches only the objects it changes. `History` keeps 500 steps. During a `preview` gesture, it shows the result without recording it; `commit` records it as a single step.
- **Stitches**: `StitchCache` regenerates only the objects whose fingerprint (shape and parameters) has changed. `to_machine` concatenates the objects, with color changes, trims, and a stitch budget for the whole document. Each rejected object carries its own error.
- **Import**: `from_machine` creates a stitch block for each color block. It is the only place where machine units become millimeters.
- **Native `.ric` file** (ADR 0014): JSON with an envelope (`format`, `version`, `saved_at`, `app`). Same document, same bytes. When read, it is untrusted input: limits, finite numbers and full validation.
- **App** (`crates/ricuci-app`, ADR 0015):
  - `Editor` (`src/editor/`) combines the document, history, cache, selection and active tool; it replaces the P4 `LoadedDesign`;
  - tools on the hoop: Select, Move, Line, Column, Fill, Shapes, Nodes and Measure (`src/editor/{tools,draw,select,nodes,measure,overlay}.rs`);
  - docked and floating panels without `egui_dock` (`src/panels/`). The frosted glass is a half-resolution texture with two passes (`src/render/glass.rs`);
  - Properties panel and Sequence tab, Trama tab with a player (`src/trama.rs`), command palette with an action registry (`src/actions.rs`, `src/palette.rs`);
  - icons: the mockup paths, drawn with `epaint` (`src/icons/`).

## Boolean geometry and stitch check (P6)

- **Booleans** (`crates/ricuci-geom/src/boolean.rs`, `boolean/snap.rs`, `offset.rs`; ADR 0016): union, difference, intersection, offset and `stroke` on an integer grid of 1/1024 mm, with exact predicates in `i64` and `i128`.
  - Snap rounding to hot pixels in two passes: intersections are computed once, exactly, and rounded once; there is no loop up to a fixed point.
  - Hierarchy of tiles for intersections and pixels; winding by faces of the planar graph.
  - Canonical output: same input, same bytes.
  - Work budget per operation: beyond the budget, `TooComplex`, within about half a second; never a block.
- **Objects** (`crates/ricuci-doc`, ADR 0017):
  - a fill has extra contours (Add or Remove: Ring, Merge, Subtract) and holes tied to the objects above;
  - coverage and stitched area in `src/area.rs`: stitched area = coverage minus the coverage of the objects above, inset by the overlap (0.4 mm);
  - a hole counts only if the bounding box of its coverage touches the fill: moving a distant shape recalculates nothing;
  - automatic actions on add (`src/auto.rs`): merge with an identical fill that touches it, otherwise holes in the fills below; a single Undo step.
- **Zone fill** (`crates/ricuci-stitch/src/zones.rs`, `fill.rs`):
  - concave regions and regions with holes are split into monotone zones, one row per interval;
  - moves between zones only along the edges or inside zones not yet stitched (small graph, funnel, Dijkstra with `BinaryHeap`): they are not visible on the finished embroidery; never a jump inside a piece;
  - per-zone reinforcement calculated by rows (erosion with a disk);
  - a single budget; beyond it, `StitchError::TooLarge`;
  - convex shapes without holes follow the earlier path (P2).
- **Stitch check** (`src/check.rs`, `order.rs`, `density.rs`):
  - seven rules, each with its correction as a `Command` (one Undo step) and a cap on problems per rule;
  - order with fewer color changes, without reversing overlapping objects (Kahn, one queue per color);
  - coverages and bounding boxes in `StitchCache`: the check does not redo the booleans at each change;
  - density map: penetrations per 1 mm cell, at most 2²⁰ cells.
- **Work budget** (ADR 0018): `Work` in `ricuci-geom`, document budget for export and for the check in `ricuci-doc`. Each cached result carries the cost it had, so stitches and the check do not depend on the cache. Beyond the budget, an object stays without stitches and the check says "Incomplete check".
- **App**: Check tab (Expert), "Before embroidering" card (Simple), numbered markers on the hoop, traffic light in the status bar, density map (`src/panels/check.rs`, `src/density.rs`); hole and merge warnings with "Undo"; Nodes on outlines; Merge and Subtract.

## Lettering, appliqué and network (P7)

- **Text** (`crates/ricuci-text`, ADR 0019):
  - fonts read with `skrifa`, as untrusted data: at most 10 MB, limits on glyphs, points and composites, CFF DICT at most 1 KiB; a budgeted job (`work.rs`) for each layout; errors, never panics;
  - height measured on the "H" (top of the outline), kerning from GPOS or `kern` pairs, arc with letters rotated on the tangent, monogram with the central initial 1.4 times taller;
  - missing glyphs are skipped and reported; no fallback font.
- **Text in the document** (`crates/ricuci-doc/src/text.rs`, `fonts.rs`): `ObjectBody::Text` with the font by reference (included; downloaded, with URL and SHA-256; local, with SHA-256), never the bytes in the `.ric` file; `FontLibrary` inside `StitchCache`; touching letters merged before the zones; "Convert to shapes"; check rules for small text, missing font and missing letters; at most 1,000 texts and 40,000 letters per document.
- **Engine** (`crates/ricuci-stitch`): `satin_fill` (satin by zones, with the direction chosen per zone), `blanket` (scalloped edge), `applique` (placement, basting, border, with `Kind::Stop`).
- **Appliqué in the document** (`crates/ricuci-doc/src/applique.rs`, ADR 0020): a stitch type for closed shapes; stops on = `Command::Stop`, stops off = color change to the same thread; cut shape in SVG (`cut_svg`).
- **Network** (`crates/ricuci-app/src/fonts_online/`, ADR 0021):
  - only on click, after consent per library (Google Fonts, Fontsource);
  - our own client: `ureq` and `rustls` on desktop, `fetch` in the browser; HTTPS only, only the library's hosts, no redirects, no cookies or Referer, a 30 s timeout, at most 10 MB;
  - file addresses rebuilt from the list (`catalog::library_file`), fingerprint checked before reading the font;
  - cache by fingerprint: app data folder on desktop, IndexedDB in the browser; "My fonts" load on the Lettering page.
- **App**: full-screen pages `pages/lettering.rs` (key T) and `pages/applique.rs` (key P); monogram frames fitted to the letters; previews in a thinned mesh, rebuilt at each change.

## Flow of an object

1. The user draws or edits an object. `ricuci-app` creates a command.
2. `ricuci-doc` applies the command to the document and records it for Undo.
3. For the changed object, `ricuci-doc` calls `ricuci-stitch` with the geometry and parameters. The result is deterministic and kept in the cache.
4. `ricuci-app` draws the stitches with wgpu and updates the stitch check.
5. On export, `ricuci-formats` quantizes (0.1 mm, y down) and writes the bytes. The app saves them to a file (desktop) or downloads them (web).

## Data

- No database. The data are files.
- **Native design**: `.ric` file, JSON (ADR 0014). It contains objects and parameters, not only stitches.
- **Machine formats**: PES, DST, JEF, EXP, VP3, HUS, VIP, ZHS and the others of the converter (exact list in P3).
- **Settings and library**: local files in the user's folder (desktop) or browser storage (web).
- **User API keys**: system keychain on desktop; session only on the web, unless the user explicitly chooses otherwise (ADR 0008).
- Dates in UTC in metadata.

## Deploy

| Environment | Where | How it is updated |
|---|---|---|
| Development | local: `cargo run -p ricuci-app`, `trunk serve` | on every change |
| Test | GitHub Actions CI (Windows and Linux), when the user creates the remote | on every push by the user |
| Production | desktop: installers for Windows, macOS and Linux; web: static page on ricuci.app | release from tags, decided by the user |

Plus (AI endpoint, monthly content) is a separate service, outside this repository (ADR 0007).

## Decisions

See the [ADR index](../adr/README.md).
