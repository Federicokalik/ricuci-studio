# ADR 0029 — Lavoro fuori dal thread dell'interfaccia

- **Stato**: Accettato (2026-12-23, inizio della P9)
- **Data**: 2026-12-23

## Contesto

Il controllo cucitura e l'anteprima del Lettering girano sul thread
dell'interfaccia: con 200 lettere un frame dura circa 270 ms
(`docs/ROADMAP.md`, P7 e P8, «Resta aperto»). La P9 li sposta fuori (decisioni
dell'utente del 2026-12-22): thread sul desktop, Web Worker nel browser.

- Il controllo gira in `ricuci-app/src/editor/mod.rs` (`refresh`:
  `to_machine` e `check`); l'anteprima del Lettering in
  `pages/lettering.rs`; la divisione in `pages/send/model.rs` e
  `pages/production.rs`; l'analisi della copia della coda usa un thread sul
  desktop e il thread dell'interfaccia nel browser
  (`pages/queue/prepare.rs`).
- Il budget di lavoro (ADR 0018) limita già ogni calcolo.
- trunk costruisce un Web Worker da un secondo binario Rust
  (`<link data-trunk rel="rust" data-type="worker">`), con il suo modulo
  wasm e il loader di wasm-bindgen.

## Decisione

1. **Crate nuovo `ricuci-jobs`** (core: niente UI, niente I/O, compila per
   wasm). Definisce `Job` (controllo di un documento, anteprima del Lettering,
   conversione di un file, divisione, miniatura, analisi di una copia della
   coda), `JobOutput` e `run(job, &Cancel) -> JobOutput`. I documenti viaggiano
   come byte `.ric` (ADR 0014); le mesh come byte di `f32` little endian; gli
   altri risultati in un formato nostro versionato. Il calcolo è quello dei
   crate core: nessuna logica doppia.
2. **Desktop**: `ricuci-app::jobs::Runner` con un gruppo di thread (al massimo
   4, al più il numero di core meno uno), canali, una chiave per richiesta
   (per esempio «controllo del documento»): una richiesta nuova sulla stessa
   chiave annulla la precedente, e vince l'ultima. `Cancel` è un flag che il
   budget controlla.
3. **Browser**: un binario `ricuci-worker` (crate `crates/ricuci-worker`,
   dipende solo dai crate core, niente egui) costruito da trunk come worker. I
   messaggi trasferiscono `ArrayBuffer` senza copie. Se il worker non parte o
   cade, il runner esegue i job sul thread dell'interfaccia a fette, come
   oggi, e lo segnala una volta.
4. **Chi lo usa**: il controllo cucitura dell'editor, l'anteprima del
   Lettering, la conversione in blocco (ADR 0027), la divisione in Invia e
   Simula, l'analisi della copia della coda nel browser, le miniature della
   Libreria. L'interfaccia mostra l'ultimo risultato valido e un segno «in
   calcolo»; non aspetta mai un job dentro un frame.
5. **Determinismo**: lo stesso job dà lo stesso risultato al byte su un
   thread, nel worker e sul thread dell'interfaccia (test).
6. **Confini**: `ricuci-jobs` entra in `CORE` (`xtask/src/boundaries.rs`);
   `ricuci-worker` dipende solo da `ricuci-jobs`, dai core e da
   `wasm-bindgen`, `js-sys`, `web-sys`.

## Conseguenze

- I frame restano brevi anche con documenti grandi; i risultati arrivano uno o
  più frame dopo la modifica.
- Il bundle web ha un secondo wasm, più piccolo (senza egui); il peso si misura
  in W0.
- Serializzare il documento a ogni richiesta costa: le richieste si
  raggruppano per frame e per chiave.

## Alternative scartate

- **Lavoro a fette sul thread dell'interfaccia anche nel browser**: niente
  worker, ma ogni fetta ruba tempo al frame; resta solo come riserva.
- **Thread wasm con memoria condivisa** (`SharedArrayBuffer`, rayon): richiede
  isolamento cross-origin e una build nightly; troppo per il guadagno.
- **Un solo thread di lavoro sul desktop**: un controllo lungo bloccherebbe
  l'anteprima del Lettering.
