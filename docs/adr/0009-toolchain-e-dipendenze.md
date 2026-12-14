# ADR 0009 — Toolchain e dipendenze fissate

- **Stato**: Accettato (2026-12-14)
- **Data**: 2026-12-14

## Contesto

L'ADR 0003 rimanda alla P1 la scelta delle versioni della UI, dopo una prova.
Più agenti lavorano in parallelo su worktree diversi (`docs/ORCHESTRAZIONE.md`):
se ognuno aggiorna una dipendenza, i branch divergono e il determinismo
(ADR 0006) si rompe fra macchine. Il 2026-12-14 crates.io offre eframe, egui ed
egui_kittest 0.38.0 (MSRV 1.95). I font di default di egui
(`epaint_default_fonts`) hanno licenza `(MIT OR Apache-2.0) AND OFL-1.1 AND
Ubuntu-font-1.0`: la Ubuntu Font Licence non è fra quelle ammesse dall'ADR 0007.
La feature `system_fonts` di eframe carica i font del sistema, diversi per
macchina.

## Decisione

- La toolchain è fissata in `rust-toolchain.toml`: Rust 1.99.1 con `rustfmt`,
  `clippy` e il target `wasm32-unknown-unknown`.
- Le dipendenze esterne si dichiarano solo in `[workspace.dependencies]` del
  `Cargo.toml` di radice, con versione esatta (`=x.y.z`). I crate le ereditano
  con `workspace = true`.
- `Cargo.lock` è nel repository. Gate e CI usano `--locked`.
- eframe si usa senza le feature `default_fonts` e `system_fonts`: l'app
  incorpora solo i propri font OFL (`crates/ricuci-app/assets/fonts/`).
- Aggiungere o aggiornare una dipendenza è un task del coordinatore: motivo nel
  commit, `cargo deny check` pulito, gate verde. Un worker che ne ha bisogno lo
  chiede.

## Conseguenze

- Ogni worktree compila le stesse versioni: i diff dei worker non toccano
  `Cargo.toml` né `Cargo.lock`.
- Gli aggiornamenti di sicurezza passano dal coordinatore; `cargo deny check`
  nel gate segnala gli avvisi.
- I caratteri che i nostri font non hanno (per esempio ideogrammi scritti con
  l'IME) non si vedono. Un test controlla che i nostri testi abbiano tutti i
  glifi; il ripiego per l'input dell'utente si decide in P7 (lettering).
- Un cambio di toolchain o della famiglia egui richiede un nuovo ADR solo se
  cambia questa politica; altrimenti basta il task del coordinatore.

## Alternative scartate

- **Versioni libere (`^x.y`) senza lock**: ogni worktree può risolvere versioni
  diverse; build non riproducibili.
- **Toolchain `stable` non fissata**: un aggiornamento di clippy rompe il gate
  senza modifiche al codice.
- **Font di default di egui**: licenza Ubuntu fuori dall'elenco dell'ADR 0007.
- **`system_fonts`**: resa diversa su ogni macchina e assente nel browser.
