<!-- English translation of ../CONVENTIONS.md. The Italian file is the reference. -->

# Conventions

Every rule here is checked by a lint, a test, or review.

## Language

- User-facing text is in Italian, with correct accents and characters. Every text goes through an i18n key, including the first one: English arrives in a later phase without touching the code.
- Code, identifiers, comments, and file names are in English.
- Documentation is in Italian.

## Documentation style

- Short sentences: one idea per sentence.
- Active voice, present tense.
- The same term for the same thing, always. No rotating synonyms. Minimal glossary: **stitch**, **object** (an element of the design with parameters), **hoop**, **underlay**, **pull compensation**, **running**, **satin column**, **fill**.
- Instructions in the imperative: "Run X", not "X should be run".
- Every claim about code or status comes with evidence: `path:line`, a commit, or a command with its result.
- Dates use the format `YYYY-MM-DD`.

## Names

- Crates: `kebab-case` with the prefix `ricuci-` (`ricuci-stitch`). Rust modules and files: `snake_case.rs`.
- Types, traits, and enums: `PascalCase`. Functions, methods, and variables: `snake_case`. Constants: `SCREAMING_SNAKE_CASE`.
- i18n keys: `snake_case` with a dot for the area (`editor.tool.fill`).
- Error codes and catalog keys in `snake_case`: add new ones, never rename them.
- No name taken from the studied program: no function names, internal class names, or interface texts (ADR 0002). The exception is tags that a file format requires for interoperability, cited in the internal format specs (internal document, not published).

## Code structure

- **Core crates** (`ricuci-geom`, `ricuci-stitch`, `ricuci-formats`, `ricuci-doc`): pure functions. Input: model types or bytes. Output: values or errors. No I/O on files, network, clock, environment variables, or global state. Reading a file is the caller's job: the caller passes the bytes.
- **Formats**: one module per format, with `read(&[u8]) -> Result<Design, Error>` and, if it exists, `write(&Design, &Options) -> Result<Vec<u8>, Error>`.
- **App** (`ricuci-app`): interface state, input, and the design. It calls the core crates and contains no stitch or format algorithms.
- **Errors**: one `enum` per crate. In `ricuci-geom` and `ricuci-stitch`, implement `std::error::Error` by hand (std only); in the others you can use `thiserror`. No `unwrap()` or `expect()` outside tests.

Example core function:

```rust
pub fn running(path: &Path, p: &RunningParams) -> Result<Vec<StitchPoint>, StitchError>
```

## Errors shown to the user

- The app shows a message in Italian through an i18n key, never the text of an internal error.
- A command that is not available says why and how to enable it (internal document, not published, cross-cutting topics).

## Contracts

- Shared types live in `crates/ricuci-doc/` and in the `pub` API of `crates/*/src/lib.rs`.
- A contract changes only with the coordinator, before the parallel waves.
- Units are part of the contract: mm `f64` with y pointing up in the model, integers in 0.1 mm with y pointing down in the formats (ADR 0006).

## Tests

| Level | Tool | Where |
|---|---|---|
| Unit | `cargo test` | `#[cfg(test)]` in `crates/*/src/` |
| Integration | `cargo test` with `samples/` and the golden files | `crates/*/tests/` |
| End-to-end | native app smoke test and wasm build with `cargo xtask`, plus the coordinator's live run | `xtask/` |

- Every fixed bug adds a test that reproduces it.
- Sample tests compare metrics with declared tolerances (internal document, not published, section 8), not point by point.
- One determinism test for each generator: two runs, same hash.
- Contract tests check the lists that must stay consistent: i18n keys used and defined, formats declared and registered.

## Git

- Conventional commits: `feat`, `fix`, `docs`, `refactor`, `test`, `chore`, with an optional scope (`feat(stitch): …`).
- One branch per phase: `pN-<slug>`. Workers use one branch per slice.
- Stage by explicit paths, **never `git add -A`**.
- No `git stash` without a name: worktrees share the same stash stack. Prefer a temporary WIP commit on your own branch.
- `--no-ff` merge to `main` at the end of a phase, with the message `Merge: PN · <titolo>` (Merge: PN · <title>). The message states what the merge closes, the test counts, and what remains open.
- **The push is always the user's.**

## Licenses

- The code is AGPL-3.0-or-later (ADR 0007). Every new source file carries the SPDX header `// SPDX-License-Identifier: AGPL-3.0-or-later`.
- Fonts: only OFL or equivalent licenses, with the license next to the file.
- `cargo-deny` blocks dependencies with incompatible licenses.

## Secrets

- Only in environment variables or CI secrets.
- Never in logs, URLs, error messages, plans, or ADRs.
- The user's API keys are saved in the system keychain on the desktop. On the web they stay in the session, unless the user explicitly chooses otherwise (ADR 0008).
- gitleaks runs in CI on the whole history.
