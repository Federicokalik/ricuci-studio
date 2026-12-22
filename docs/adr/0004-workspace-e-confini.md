# ADR 0004 — Workspace cargo e confini fra crate

- **Stato**: Accettato (2026-12-13)
- **Data**: 2026-12-13

## Contesto

Il motore di punti, i formati e il modello devono girare sia nativi sia in wasm,
ed essere testabili senza UI. `spec/DIRETTIVE-MOTORE.md` chiede un motore senza
dipendenze esterne e deterministico. Più worker lavorano in parallelo su parti
diverse.

## Decisione

- Un workspace cargo, edition 2024, con questi crate:
  - `crates/ricuci-geom`: geometria;
  - `crates/ricuci-stitch`: motore di punti;
  - `crates/ricuci-formats`: formati macchina;
  - `crates/ricuci-doc`: modello del documento e comandi;
  - `crates/ricuci-text`: font e testo ricamabile (aggiunto dall'ADR 0019,
    2026-12-22);
  - `crates/ricuci-app`: interfaccia;
  - `xtask/`: strumenti di sviluppo e gate.
- `ricuci-geom` e `ricuci-stitch` usano solo `std`.
- Nessun crate core (`geom`, `stitch`, `formats`, `doc`) dipende da egui, eframe,
  wgpu o winit, né fa I/O di piattaforma.
- Ogni crate core compila per `wasm32-unknown-unknown`.
- Il gate è `cargo xtask gate`: `fmt --check`, `clippy -D warnings`,
  `test --workspace`, build wasm, `cargo-deny`, test dei confini, controllo
  della stanza pulita.
- I contratti sono l'API `pub` dei crate core e il modello in `ricuci-doc`. Li
  cambia solo il coordinatore.

## Conseguenze

- I worker hanno confini netti: un crate o un gruppo di moduli ciascuno.
- Il motore si prova con `cargo test` sui campioni, senza aprire l'app.
- Lo stesso codice serve desktop, web, una futura CLI e il server MCP.
- `geom` e `stitch` riscrivono piccole utilità che un crate esterno darebbe già
  pronte.

## Alternative scartate

- **Un solo crate**: confini non controllabili, worker sugli stessi file.
- **Dipendenze libere nel motore** (per esempio crate di geometria): più rischi
  per wasm e per il determinismo; la spec chiede solo `std`.
- **Monorepo pnpm insieme al convertitore TS**: mescola due stack e due licenze.
