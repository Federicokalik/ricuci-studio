# Architecture Decision Records

[Italiano](README.it.md) · English index. The ADRs themselves are in Italian;
the Italian index is the reference.

Every architectural decision has a numbered file. An accepted decision does
not change: a new ADR replaces it and cites it. Template:
[0000-template.md](0000-template.md).

## When an ADR is needed

- The decision would be costly to change later: structure, data, security,
  hosting, public contracts, load-bearing dependencies.
- Several agents or people must follow it without arguing it again.
- There are serious alternatives that were rejected, and the reason must be
  remembered.

A local, reversible choice needs no ADR: the phase plan is enough.

## States

`Proposed` → `Accepted` → (possibly) `Replaced by ADR NNNN`. A proposed ADR that
is turned down becomes `Rejected`, with the reason.

## Index

| ADR | Title | Summary | State |
|---|---|---|---|
| [0001](0001-metodo-di-lavoro.md) | Method of work: ADRs, a phased roadmap, orchestration by levels | Decisions that would be costly to change become ADRs; work follows phases; tasks go to sub-agents, the coordinator or workers by difficulty. | Accepted |
| [0002](0002-stanza-pulita.md) | The repository is the clean room | Only behaviour specs in our own words, our own samples and our own code; the dirty-room material never enters. | Accepted |
| [0003](0003-ui-rust-egui.md) | UI in Rust with egui and eframe, desktop and web from the same code | egui, eframe and wgpu; the same `ricuci-app` crate builds natively and for wasm. | Accepted |
| [0004](0004-workspace-e-confini.md) | Cargo workspace and boundaries between crates | Core crates without UI or platform I/O, building for wasm; only the app depends on egui; an xtask check enforces it. | Accepted |
| [0005](0005-formati-in-rust.md) | Machine formats in Rust, with the TS converter as oracle | 13 readers and 10 writers in `ricuci-formats`, checked against goldens from a pinned build of the TypeScript converter. | Accepted |
| [0006](0006-modello-e-punti.md) | The object is the source of truth; stitches are derived and deterministic | Vector objects with parameters; stitches are generated, the same to the bit for the same input; mm, y up. | Accepted |
| [0007](0007-licenza-agpl.md) | AGPL-3.0 licence, Plus outside the repository | The code is AGPL-3.0-or-later; the Plus service (AI endpoint, monthly content) stays outside. | Accepted |
| [0008](0008-ia-e-mcp.md) | AI: interchangeable providers, MCP on the desktop only, network only by choice | One provider interface (Plus, own key, local model, MCP); no network call without an action of the user. | Accepted |
| [0009](0009-toolchain-e-dipendenze.md) | Pinned toolchain and dependencies | Rust 1.99.1 pinned; dependencies declared in the workspace and checked by cargo-deny. | Accepted |
| [0010](0010-aritmetica-deterministica.md) | Deterministic arithmetic in the stitch engine | Only operations that IEEE 754 defines as exact in the geometry and stitch crates; own sine and cosine. | Accepted |
| [0011](0011-formati-macchina.md) | Machine formats: contract, oracle and attributions | The machine-design contract in `ricuci-doc`, goldens from the oracle, attribution of third-party tables. | Accepted |
| [0012](0012-anteprima-punti-e-file.md) | Stitch preview with wgpu, and files in the app | Instanced segment meshes drawn with wgpu; opening and saving files on desktop and web. | Accepted |
| [0013](0013-documento-e-comandi.md) | Document model, commands and Undo | `Document` with objects in stitch order; every change is a command, with Undo and Redo. | Accepted |
| [0014](0014-formato-nativo-ric.md) | Native `.ric` format | A versioned UTF-8 JSON file; unknown fields are tolerated; dates in UTC. | Accepted |
| [0015](0015-interfaccia-editor.md) | Editor interface | Docked and floating panels without `egui_dock`, tools on the hoop, Properties and Sequence panels. | Accepted |
| [0016](0016-booleane-e-offset.md) | Booleans and offsets in `ricuci-geom` | Our own sweep-line booleans and offsets, deterministic, with no dependency. | Accepted |
| [0017](0017-contorni-fori-controllo.md) | Contours, bound holes, merge, zones and stitch check | Objects with added and cut contours, automatic holes under overlaps, and the rules of the stitch check. | Accepted |
| [0018](0018-budget-di-lavoro.md) | Geometry work budget and determinism with the cache | A shared work budget counts work and memory before allocating; caching never changes results. | Accepted |
| [0019](0019-testo-ricamabile.md) | Embroiderable text | The `ricuci-text` crate: font outlines, layout on a line, arc or monogram, deterministic. | Accepted |
| [0020](0020-applique-guidato.md) | Guided appliqué | An appliqué stitch type with placement, tack-down and cover steps, set from a dedicated page. | Accepted |
| [0021](0021-rete-e-librerie-di-font.md) | Network and font libraries | Online font lists and downloads only on a click; no telemetry; verified, cached files. | Accepted |
| [0022](0022-divisione-su-piu-telai.md) | Splitting over several hoops | A grid of equal cells with overlap and alignment marks; parts that a machine can sew one by one. | Accepted |
| [0023](0023-macchine-invio-coda.md) | Machines, compatibility, simulation, sending and queue | Presets per brand, a compatibility check per file, verified writing to USB sticks and folders, a production queue. | Accepted |
| [0024](0024-schede-e-stampa-pdf.md) | Work sheets and 1:1 print in PDF | The `ricuci-print` crate lays out A4 and Letter pages; PDFs at true scale. | Accepted |
| [0025](0025-primo-avvio-macchine-impostazioni.md) | First start, machine models, settings and Home | Machine models as verified data, a first start under a minute, persistent settings, a Home page. | Accepted |
| [0026](0026-libreria-fili-e-disegni.md) | Thread and design library | The `ricuci-threads` crate: catalogues, CIEDE2000 matching, equivalents across brands, the user's drawer. | Accepted |
| [0027](0027-conversione-in-blocco.md) | Batch conversion | A pure per-file conversion core with a report per file; folders on the desktop, a ZIP in the browser. | Accepted |
| [0028](0028-cronologia-delle-versioni.md) | Version history | Compressed snapshots of the document, automatic and named, with retention rules, compare and restore. | Accepted |
| [0029](0029-lavoro-fuori-dal-thread.md) | Work off the interface thread | The `ricuci-jobs` crate; threads on the desktop and a Web Worker in the browser, same results. | Accepted |
| [0030](0030-import-svg-e-forme-grandi.md) | SVG import and shapes with thousands of vertices | `usvg` without text or images, with limits for hostile files; a faster engine for large shapes. | Accepted |
| [0031](0031-pubblicazione-dal-repository-interno.md) | Publishing from the internal repository | The public repository is a deterministic export: private folders out of the history, the maintainer as sole author. | Accepted |
