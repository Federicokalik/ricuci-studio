<p align="center">
  <img src="docs/assets/logo-patch.png" alt="The Ricuci Studio mark, embroidered as a patch on denim" width="168">
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/wordmark-dark.svg">
    <img src="docs/assets/wordmark-light.svg" alt="Ricuci Studio" height="56">
  </picture>
</p>

<p align="center">
  An embroidery design program for every machine brand, from the drawing to the
  stitches. Written in Rust; the same code runs on the desktop and in the browser.
</p>

<p align="center">
  <a href="https://github.com/Federicokalik/ricuci-studio/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/Federicokalik/ricuci-studio/actions/workflows/ci.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="License: AGPL-3.0-or-later" src="https://img.shields.io/badge/license-AGPL--3.0--or--later-blue"></a>
  <a href="https://github.com/Federicokalik/ricuci-studio/releases"><img alt="Version" src="https://img.shields.io/github/v/release/Federicokalik/ricuci-studio?include_prereleases&label=version"></a>
  <a href="rust-toolchain.toml"><img alt="Rust 1.99.1" src="https://img.shields.io/badge/rust-1.99.1-orange?logo=rust"></a>
  <img alt="Platforms: Windows, macOS, Linux, Web" src="https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux%20%7C%20Web-lightgrey">
  <img alt="Status: alpha" src="https://img.shields.io/badge/status-alpha-red">
  <a href="https://github.com/Federicokalik/ricuci-studio/commits/main"><img alt="Last commit" src="https://img.shields.io/github/last-commit/Federicokalik/ricuci-studio"></a>
  <a href="https://github.com/Federicokalik/ricuci-studio/issues"><img alt="Issues" src="https://img.shields.io/github/issues/Federicokalik/ricuci-studio"></a>
</p>

<p align="center">
  <b>English</b> · <a href="README.it.md">Italiano</a> ·
  <a href="https://federicokalik.github.io/ricuci-studio/">Web demo</a> ·
  <a href="https://github.com/Federicokalik/ricuci-studio/releases">Download</a> ·
  <a href="ROADMAP.md">Roadmap</a>
</p>

> **Status: 0.0.10-alpha.** The program works end to end, but it is young:
> expect rough edges, and keep a copy of your files. The interface is in
> Italian for now; English and other languages come in phase P11.

Ricuci Studio grows out of [Ricuci](https://ricuci.app), the universal
embroidery file converter.

## Screenshots

<table>
  <tr>
    <td><img src="docs/assets/screenshots/editor.png" alt="The editor in the realistic view, with a design on the hoop of a Brother PE900"></td>
    <td><img src="docs/assets/screenshots/simulate.png" alt="Simulation on denim, with the A4 work sheet and a quick quote"></td>
  </tr>
  <tr>
    <td align="center">Editor, realistic view</td>
    <td align="center">Simulation on fabric and work sheet</td>
  </tr>
  <tr>
    <td><img src="docs/assets/screenshots/library.png" alt="The thread library: 21,138 threads with equivalents across brands"></td>
    <td><img src="docs/assets/screenshots/lettering.png" alt="Lettering on an arc in a script font"></td>
  </tr>
  <tr>
    <td align="center">Thread library with cross-brand equivalents</td>
    <td align="center">Lettering on an arc</td>
  </tr>
</table>

The interface is in Italian for now (see the note above). The design shown
comes from the public test corpus of the formats.

## What it does

- **Design**: vector objects (lines, satin columns, fills, shapes) with their
  parameters; stitches are generated from the objects, always the same for the
  same input.
- **Lettering and monograms**, with built-in fonts and fonts from online
  libraries, on a line or on an arc.
- **Appliqué**, guided step by step.
- **Stitch check** before embroidering, with a density map and automatic fixes.
- **Machine files**: reads 13 formats and writes 10 (PES, DST, JEF, EXP, VP3,
  HUS, XXX, PEC, SEW, SHV, VIP, ZHS, PCS), with a compatibility check for each
  machine.
- **Production**: split a large design over several hoopings, simulate it on
  fabric, print a work sheet and a 1:1 placement sheet, send the files to a USB
  stick, and keep a production queue.
- **Management**: first start with 179 machine models, a library of 21,138
  threads from 77 catalogues with cross-brand equivalents, batch conversion with
  a report, version history with compare and restore, SVG import.
- **Desktop and web** from the same code; the heavy work runs off the
  interface thread (a Web Worker in the browser).

## Try it

- **In the browser**: open the [web demo](https://federicokalik.github.io/ricuci-studio/).
  Everything stays in your browser; the program uses the network only when you
  ask (for example to download a font).
- **On your computer**: download the archive for your system from
  [Releases](https://github.com/Federicokalik/ricuci-studio/releases), extract
  it and start `ricuci-app`. The binaries are not signed yet:
  - Windows: SmartScreen may warn; choose «More info», then «Run anyway»;
  - macOS: open it with right click, «Open», or run
    `xattr -d com.apple.quarantine ricuci-app` once;
  - Linux: `chmod +x ricuci-app` if needed.

## Build from source

You need Rust (the version is pinned in `rust-toolchain.toml`). For the web
build you need [trunk](https://trunkrs.dev); for the full gate also
`cargo-deny` and `gitleaks`.

| Command | What it does |
|---|---|
| `cargo run -p ricuci-app [-- file]` | Opens the native app, with a design if given |
| `cargo run -p ricuci-app -- --dev` | The app with a frame counter (`Ctrl+Shift+F` hides it) |
| `cargo xtask gate` | Every check before a delivery: fmt, clippy, tests, wasm, boundaries, clean room, SPDX, licences, secrets |
| `cargo xtask wasm` | Web bundle in `dist/` with trunk; in the page, `?dev`, `?bench` and `?gl` (WebGL only) |
| `cargo xtask smoke` | Opens the native app and closes it after a few frames |
| `cargo xtask bench [--runs N] [file]` | Measures the frame rate (release, no vsync) |
| `cargo xtask convert <in> <out>` | Converts a machine file to another format |
| `cargo xtask boundaries` | Only the dependency rules between crates |
| `cargo xtask logo` | The logo of this README, in `docs/assets/` |

Some tests read private samples (`samples/`) that are not in this repository:
without them they are skipped, with a note.

## Repository

```text
crates/              the cargo workspace
  ricuci-geom/       geometry: paths, booleans, offsets
  ricuci-stitch/     stitch engine
  ricuci-formats/    machine formats, machine models, batch conversion
  ricuci-doc/        document model, commands, .ric files, versions, SVG import
  ricuci-text/       lettering: fonts and layout
  ricuci-threads/    thread catalogues and colour matching
  ricuci-print/      PDF work sheets and print
  ricuci-jobs/       work that runs off the interface thread
  ricuci-worker/     the Web Worker of the browser build
  ricuci-app/        egui interface, native and web
xtask/               gate, checks, web build, tools
web/                 page and trunk configuration of the web build
data/                machine models and thread catalogues, with their sources
docs/                vision, architecture, UI, conventions, ADRs
.github/workflows/   CI on Linux, Windows and macOS; release; web demo
```

## Documentation

| Document | Topic |
|---|---|
| [Vision](docs/en/vision.md) · [it](docs/00-VISIONE.md) | Problem, goals, non-goals, people, principles |
| [Architecture](docs/en/architecture.md) · [it](docs/01-ARCHITETTURA.md) | Crates, boundaries, flow, data |
| [UI](docs/en/ui.md) · [it](docs/02-UI.md) | Screens, interface principles, tokens |
| [Conventions](docs/en/conventions.md) · [it](docs/CONVENTIONS.md) | Code, tests, git, licences, secrets |
| [ADRs](docs/adr/README.md) | The architecture decisions (in Italian, with an English index) |
| [Roadmap](ROADMAP.md) | Phases done and next |
| [AGENTS.md](AGENTS.md) | Rules for agents and contributors, and how the project is built |
| [CONTRIBUTING.md](CONTRIBUTING.md) | How to contribute |
| [SECURITY.md](SECURITY.md) | How to report a vulnerability |

## Editor shortcuts

| Keys | Action |
|---|---|
| V, H, R, S, F, U | Select, Move, Line, Column, Fill, Shapes |
| A, M | Nodes, Measure (Expert mode only) |
| Enter, double click | Closes the current line; Backspace removes the last node, Esc cancels |
| Shift, Alt (Shapes) | Square or circle; from the centre |
| Ctrl (while drawing or moving) | Snap to the 2.5 mm grid |
| Arrows, Shift+arrows | Moves the selection by 0.1 mm or 1 mm |
| Ctrl+Z, Ctrl+Shift+Z | Undo, Redo |
| Ctrl+N, Ctrl+O, Ctrl+S, Ctrl+Shift+S | New, Open, Save (`.ric`), Save as |
| Ctrl+D, Ctrl+C, Ctrl+V, Ctrl+A, Delete | Duplicate, Copy, Paste, Select all, Delete |
| 1, 2, 3 | Realistic, Stitches, Outlines views |
| Ctrl+K | Command palette |
| L, Ctrl+, | Library, Settings |
| Ctrl+J | Join the selected objects (Expert) |
| Ctrl+Shift+C, D | Stitch check, density map |
| Double click on a segment (Nodes) | Adds a node |
| Shift+E, Shift+P, Shift+T | Simple/Expert, docked/floating panels, theme |
| Ctrl+0, Ctrl++, Ctrl+− | Fit, zoom in, zoom out |

## How it is built

One maintainer builds Ricuci Studio with AI agents: Claude Code coordinates,
Codex and OpenCode work on separate slices, and every phase ends with a review
and a live run. The method, the rules and the clean-room process are in
[AGENTS.md](AGENTS.md) and in ADR 0001 and ADR 0002.

## License

[AGPL-3.0-or-later](LICENSE) (ADR 0007). Third-party parts keep their own
licences: fonts under the SIL Open Font License, thread catalogues under the
GPL, format tables under MIT. See [NOTICE](NOTICE).
