# Contributing

**English** · [Italiano](CONTRIBUTING.it.md)

Thank you for your interest in Ricuci Studio. The project is an alpha and is
built by one maintainer with AI agents (see [AGENTS.md](AGENTS.md)), so the
way changes come in is a little different from other projects.

## Before you start

- Read [AGENTS.md](AGENTS.md): the rules there apply to people too. The most
  important ones are the **clean room** (never use decompiled code or the
  content of proprietary embroidery programs) and **deterministic stitches**.
- For anything larger than a small fix, open an issue first and describe what
  you want to change. Decisions that would be costly to change later need an
  ADR (`docs/adr/`), and the maintainer writes or accepts it.

## Reporting a bug

Open an issue with:

- what you did, what you expected and what happened;
- the version (`0.0.10-alpha`), the system (Windows, macOS, Linux or the
  browser) and, for the browser, its name and version;
- a design file that shows the problem, if you can share it. Do not attach
  files you are not allowed to share.

Security problems: see [SECURITY.md](SECURITY.md), not a public issue.

## Changing the code

1. Fork the repository and create a branch.
2. Build and test with `cargo xtask gate`. It needs Rust (pinned in
   `rust-toolchain.toml`), [trunk](https://trunkrs.dev), `cargo-deny` and
   `gitleaks`. Some tests read private samples that are not in this
   repository; without them they are skipped, with a note.
3. Follow the Rust rules in [AGENTS.md](AGENTS.md): `cargo fmt`, `cargo clippy
   -- -D warnings`, no `unwrap()` outside tests, errors instead of panics,
   tests next to the code.
4. Text for the user goes through the i18n keys in
   `crates/ricuci-app/locales/it.toml` (Italian for now). Code and comments
   are in English.
5. Use Conventional Commits (`feat`, `fix`, `docs`, `refactor`, `test`,
   `chore`). English or Italian is fine.
6. Open a pull request that says what changes and how you tested it.

## How a pull request lands

The public repository is exported from the maintainer's working copy
(ADR 0031). When a pull request is accepted, the maintainer applies it there
with your authorship, and it comes back here with the next export. The pull
request is then closed with a link to the commit.

## Licence

By contributing you agree that your contribution is licensed under the
[AGPL-3.0-or-later](LICENSE), like the rest of the project.
