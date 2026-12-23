# AGENTS.md — Ricuci Studio

[Italiano](AGENTS.it.md)

Rules for every agent that works in this repository: Claude Code, Codex,
OpenCode and others. People who contribute follow the same rules. The second
half of this file says how the project is built: the method that the
maintainer and the agents used from the first phase.

Read `README.md` first, then the roadmap (`ROADMAP.md`) and the ADRs in
`docs/adr/`. Accepted ADRs are binding: to change a decision, write a new ADR
that replaces the old one.

## Rules for every agent

- **Read-only**: `LICENSE`. In the maintainer's working copy also `spec/`,
  `samples/` and `docs/ui/mockup/`. These folders are private and are not in
  the public repository (ADR 0031). Only the coordinator updates `spec/`.
- **No secrets in the repository**: no `.env`, keys, tokens or credentials.
  gitleaks scans the whole history in CI.
- **Stack**: Rust (edition 2024), a cargo workspace. UI with egui/eframe and a
  wgpu renderer. Web build for `wasm32-unknown-unknown` with trunk (ADR 0003).
- **Architecture**:
  - the core crates `ricuci-geom`, `ricuci-stitch`, `ricuci-formats` and
    `ricuci-doc` do not depend on the UI and do no platform I/O (ADR 0004);
  - `ricuci-geom` and `ricuci-stitch` use only `std` (ADR 0004);
  - every core crate builds for `wasm32-unknown-unknown` (ADR 0004);
  - only `ricuci-app` depends on egui (ADR 0003);
  - the vector object with its parameters is the source of truth; stitches
    are derived from it (ADR 0006).
- **Contracts** live in `crates/ricuci-doc/` and in the `pub` API of
  `crates/*/src/lib.rs`. Only the coordinator changes them.
- **Dates** in UTC in metadata and files. Local time is for display only.
- **Languages**:
  - text for the user is in Italian, always through i18n keys (other languages
    come in phase P11);
  - code, identifiers and comments are in English;
  - public documentation is in English with an Italian translation;
    the documents in `docs/` and the ADRs are in Italian, with English
    translations in `docs/en/` and an English ADR index.
- **Domain rules**:
  - **Clean room (ADR 0002).** Never read or use decompiled code, the binaries
    of PE-DESIGN or of other proprietary programs, or the output of
    decompilers. Never copy names, texts, icons or content (fonts, designs,
    motifs) of Brother or of other programs. Knowledge of behaviour comes only
    from the project's behaviour specs, written in our own words, and from
    public documentation.
  - **Deterministic stitches (ADR 0006).** Same input, same stitches, to the
    bit. No randomness without a seed, no dependency on time.
  - **Units (ADR 0006).** In the model: millimetres as `f64`, y up. In machine
    formats: integers in 0.1 mm, y down. The conversion happens in one place,
    on output.
  - **Network only by the user's choice (ADR 0008).** No network call without
    an explicit action. The user's API keys never reach logs, design files or
    error messages.
  - **Plus stays out of the repository (ADR 0007).** The Plus AI endpoint and
    the monthly content do not enter here.
- **Before calling it done**: `cargo xtask gate` must pass.
- **Commits** follow Conventional Commits (`feat`, `fix`, `docs`, `refactor`,
  `test`, `chore`), with an optional scope (`feat(stitch): …`). The project's
  messages are in Italian; contributors may write in English. Stage explicit
  paths, **never `git add -A`**. No `git stash` without a name. **Agents never
  push.**
- **Commit author**: only the human author. No `Co-Authored-By` line, from
  Claude or any other agent, even when the tool suggests one (the maintainer's
  decision of 2026-12-23).

## Rust

- Edition 2024. `cargo fmt` and `cargo clippy -- -D warnings` clean.
- No `unwrap()` or `expect()` outside tests. Errors as one `enum` per crate;
  `thiserror` is allowed outside `ricuci-geom` and `ricuci-stitch`.
- No `unsafe` without a `// SAFETY:` comment that states the invariant.
- No `panic!` in libraries on user input: return an error.
- A new dependency needs a reason in the commit and must pass `cargo-deny`
  (licences compatible with AGPL-3.0).
- Unit tests next to the code (`#[cfg(test)]`); tests on samples and corpora
  in `crates/*/tests/`.

## How we work

Ricuci Studio is built by one maintainer with AI agents. The method is
recorded in ADR 0001 and it has not changed since the first phase.

- **Phases.** The roadmap is a sequence of phases (P0, P1, …). Each phase has
  deliverables and a definition of done that a test or a live run proves. A
  phase opens with a written plan and closes with a merge on `main`.
- **Decisions.** A decision that would be expensive to change later becomes an
  ADR before the code that depends on it.
- **Three levels of work**, assigned by difficulty, not by volume:
  1. simple and repetitive tasks with a fixed scheme go to cheap sub-agents,
     and a mechanical check accepts the result;
  2. medium tasks (few files, one local decision) are done by the coordinator,
     Claude Code;
  3. heavy slices (a module with its tests, a section of the UI) go to
     workers, each in its own git worktree and branch: Codex on the core
     crates, OpenCode on the app. The coordinator keeps the contracts, the
     clean room, security, review, integration and the merge.
- **Waves.** In each phase:
  - wave 0: the coordinator writes the ADRs, the contracts and the specs, with
    the tests of the definition of done marked `#[ignore]`;
  - wave 1: the workers implement in parallel, on disjoint files;
  - wave 2: the coordinator reviews every diff, merges, fixes and runs the gate.
- **Security reviews.** An independent read-only agent reviews every sensitive
  area (file parsing, the network, local storage, sending files to the
  machine) before the phase closes. Its findings are fixed in the same phase.
- **Live runs.** Before a phase closes, the coordinator drives the real app,
  native and in the browser, through the new flows, and fixes what a person
  would notice.
- **Clean room.** The behaviour of other programs is studied outside this
  repository. Only behaviour specs, in our own words and with the class of
  evidence, enter the maintainer's working copy (ADR 0002).
- **Publication.** The public repository is exported from the maintainer's
  working copy with a deterministic rewrite: the private folders leave the
  history, and the history keeps the maintainer as its only author
  (ADR 0031).

## If you are a worker

The coordinator is Claude Code. The coordinator gives each worker a task
spec.

- Follow the spec of your task. To ask the coordinator a question, use
  `orca orchestration ask`. Then stop and wait for the answer.
- Change **only** the paths that the spec gives you. To change a contract or a
  file of another worker, ask the coordinator.
- Use the `trunk serve` port that the spec gives you.
- Do not start a long-running server by hand from a tool call. Use the `xtask`
  commands, or ask.
- Commit **only on your branch**. **Never merge into `main`, never push.**
- At the end, report the files you changed, the commands you ran with their
  results, and what is still open.

## If you contribute from GitHub

See [CONTRIBUTING.md](CONTRIBUTING.md). Pull requests are welcome. The
maintainer applies accepted changes to the working copy, and they come back to
GitHub with the next export, under your name.
