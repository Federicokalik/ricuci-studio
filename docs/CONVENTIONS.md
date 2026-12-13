# Convenzioni

Ogni regola qui si verifica con un lint, con un test o in review.

## Lingua

- Testi per l'utente in italiano, con accenti e caratteri corretti. Ogni testo
  passa da una chiave i18n, anche il primo: l'inglese arriva in una fase
  successiva senza toccare il codice.
- Codice, identificatori, commenti e nomi di file in inglese.
- Documentazione in italiano.

## Stile della documentazione

- Frasi brevi: una idea per frase.
- Voce attiva, tempo presente.
- Lo stesso termine per la stessa cosa, sempre. Niente sinonimi a rotazione.
  Glossario minimo: **punto** (stitch), **oggetto** (elemento del disegno con
  parametri), **telaio** (hoop), **rinforzo** (underlay), **compensazione**
  (pull compensation), **filza** (running), **colonna satin**, **riempimento**.
- Istruzioni all'imperativo: «Esegui X», non «X dovrebbe essere eseguito».
- Ogni affermazione su codice o stato porta l'evidenza: `percorso:riga`, commit,
  comando con esito.
- Date in formato `AAAA-MM-GG`.

## Nomi

- Crate: `kebab-case` con prefisso `ricuci-` (`ricuci-stitch`). Moduli e file
  Rust: `snake_case.rs`.
- Tipi, trait ed enum: `PascalCase`. Funzioni, metodi e variabili: `snake_case`.
  Costanti: `SCREAMING_SNAKE_CASE`.
- Chiavi i18n: `snake_case` con il punto per l'area (`editor.tool.fill`).
- Codici di errore e chiavi di catalogo in `snake_case`: si aggiungono, non si
  rinominano.
- Nessun nome preso dal programma studiato: nomi di funzioni, classi interne,
  testi dell'interfaccia (ADR 0002). Fanno eccezione i tag che un formato di file
  richiede per l'interoperabilità, citati in `spec/formats/`.

## Struttura del codice

- **Crate core** (`ricuci-geom`, `ricuci-stitch`, `ricuci-formats`,
  `ricuci-doc`): funzioni pure. Input: tipi del modello o byte. Output: valori o
  errori. Niente I/O su file, rete, orologio, variabili d'ambiente o stato
  globale. La lettura di un file è del chiamante, che passa i byte.
- **Formati**: un modulo per formato, con `read(&[u8]) -> Result<Design, Error>`
  e, se esiste, `write(&Design, &Options) -> Result<Vec<u8>, Error>`.
- **App** (`ricuci-app`): stato dell'interfaccia, input e disegno. Chiama i crate
  core, non contiene algoritmi di punti o di formato.
- **Errori**: un `enum` per crate. In `ricuci-geom` e `ricuci-stitch` implementa
  `std::error::Error` a mano (solo `std`); negli altri si può usare
  `thiserror`. Niente `unwrap()` o `expect()` fuori dai test.

Esempio di funzione core:

```rust
pub fn running(path: &Path, p: &RunningParams) -> Result<Vec<StitchPoint>, StitchError>
```

## Errori per l'utente

- L'app mostra un messaggio in italiano tramite chiave i18n, mai il testo di un
  errore interno.
- Un comando non disponibile dice perché e come attivarlo
  (`docs/ricerca/flussi-pe-design.md`, temi trasversali).

## Contratti

- Tipi condivisi in `crates/ricuci-doc/` e nell'API `pub` di
  `crates/*/src/lib.rs`.
- Un contratto cambia solo con il coordinatore, prima delle ondate parallele.
- Le unità sono parte del contratto: mm `f64` con y verso l'alto nel modello,
  interi da 0,1 mm con y verso il basso nei formati (ADR 0006).

## Test

| Livello | Strumento | Dove |
|---|---|---|
| Unità | `cargo test` | `#[cfg(test)]` in `crates/*/src/` |
| Integrazione | `cargo test` con `samples/` e i golden | `crates/*/tests/` |
| End-to-end | smoke dell'app nativa e build wasm con `cargo xtask`, più il run live del coordinatore | `xtask/` |

- Ogni bug corretto aggiunge un test che lo riproduce.
- I test sui campioni confrontano metriche con tolleranze dichiarate
  (`spec/DIRETTIVE-MOTORE.md` §8), non punti uno per uno.
- Un test di determinismo per ogni generatore: due esecuzioni, stesso hash.
- I test di contratto controllano gli elenchi che devono restare coerenti:
  chiavi i18n usate e definite, formati dichiarati e registrati.

## Git

- Commit convenzionali: `feat`, `fix`, `docs`, `refactor`, `test`, `chore`, con
  ambito facoltativo (`feat(stitch): …`).
- Un branch per fase: `pN-<slug>`. I worker usano un branch per slice.
- Staging per percorsi espliciti, **mai `git add -A`**.
- Niente `git stash` senza nome: i worktree condividono lo stesso stack di stash.
  Meglio un commit WIP temporaneo sul proprio branch.
- Merge `--no-ff` su `main` a fine fase, con il messaggio `Merge: PN · <titolo>`.
  Il messaggio riporta che cosa chiude, i conteggi dei test e che cosa resta
  aperto.
- **Il push è sempre dell'utente.**

## Licenze

- Il codice è AGPL-3.0-or-later (ADR 0007). Ogni file sorgente nuovo porta
  l'intestazione SPDX `// SPDX-License-Identifier: AGPL-3.0-or-later`.
- Font solo OFL o equivalenti, con la licenza accanto al file.
- `cargo-deny` blocca le dipendenze con licenze incompatibili.

## Segreti

- Solo in variabili d'ambiente o nei secret della CI.
- Mai nei log, negli URL, nei messaggi di errore, nei piani o negli ADR.
- Le chiavi API dell'utente si salvano nel portachiavi del sistema sul desktop;
  sul web restano nella sessione, salvo scelta esplicita (ADR 0008).
- gitleaks in CI su tutta la storia.
