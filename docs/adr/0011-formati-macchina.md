# ADR 0011 — Formati macchina: contratto, oracolo e attribuzioni

- **Stato**: Accettato (2026-12-18, con il piano della P3)
- **Data**: 2026-12-18
- **Integra**: ADR 0005, ADR 0007, ADR 0010

## Contesto

La P3 porta in Rust il convertitore TS v0.4.0 (ADR 0005). Il piano
(`docs/plans/P3-formati.md`) ha verificato sul codice del TS:

- Le coordinate dell'IR sono in 0,1 mm, con la convenzione di pyembroidery
  (y verso il basso). Possono essere **frazionarie**: il lettore VP3 divide per
  100, il lettore PCS moltiplica per 5/3.
- Una parte del codice TS non è dello stesso autore. Il `NOTICE` del TS
  dichiara due fonti:
  - porting da **pyembroidery** (MIT): EmbCompress, lettore ZHS, encoder
    (Transcoder), convenzioni HUS/VIP, tabelle dei fili;
  - una tabella di **libembroidery** (zlib), modificata: la chiave dei colori
    VIP.

  Gli ADR 0005 e 0007 parlano solo di «stesso autore».
- La CLI del TS converte, ma non stampa i punti letti.
- Lo scrittore JEF usa l'ora corrente come data di default.
- Il TS non ha trigonometria. Ha però una semantica numerica del JavaScript che
  tocca i byte:
  - interi a 32 bit nelle operazioni sui bit;
  - −1 alla fine dei dati;
  - arrotondamento alla pari (`pyround`);
  - `float32`.

## Decisione

1. **Contratto del disegno macchina** in `ricuci-doc`, modulo `machine`:
   - `MachineDesign { records, threads, hoop, info }`;
   - `Record { x: f64, y: f64, command }`, in 0,1 mm con y verso il basso;
   - `Command`: `Stitch`, `Jump`, `Trim`, `ColorChange`, `Stop`, `End`.

   Le coordinate sono `f64` per tenere la parità al bit con il TS anche su VP3
   e PCS. Gli scrittori quantizzano. `ricuci-formats` legge e scrive questi
   tipi; dalla P5 `ricuci-doc` li usa per il blocco di punti importato.
2. **Oracolo fissato.**
   - È il commit `34f4a49a5991474ec4afd7c7d4799835ed43a064` (tag `v0.4.0`)
     di `github.com/Federicokalik/embroidery-converter-kit`.
   - `cargo xtask oracle` lo clona in `target/oracle/`.
   - `cargo xtask golden` compila il core con pnpm e tsup. Poi lancia
     `xtask/golden/dump.mjs`, che scrive il corpus e i golden.
   - I golden si committano. Node serve solo per rigenerarli: non entra nel
     gate né nella CI.
3. **Golden in testo a righe**, formato nostro:
   - una riga per record, con i numeri nella forma più breve del JavaScript,
     che si rilegge identica in `f64`;
   - righe separate da tab per i fili, il telaio, l'estensione e gli errori.

   I test li leggono senza dipendenze. Le differenze si leggono con `git
   diff`. Il corpus e i golden insieme stanno sotto 5 MB.
4. **ADR 0010 esteso a `ricuci-formats`.**
   - `crates/ricuci-formats/clippy.toml` vieta gli stessi metodi.
   - L'arrotondamento di `pyround` è `f64::round_ties_even`.
   - La conversione a `float32` è `as f32`, con arrotondamento alla pari.
5. **Niente orologio nel core.**
   - La data JEF arriva dal chiamante, in `WriteOptions::date`.
   - Senza data lo scrittore usa una costante documentata.
   - L'app passerà l'ora UTC.
6. **Attribuzioni.**
   - `NOTICE` in radice cita pyembroidery (MIT) e libembroidery (zlib,
     tabella modificata), con le loro note.
   - Ogni file portato da codice di terzi ha, sotto l'intestazione SPDX AGPL,
     una riga che dice da dove viene.
   - Il corpus copiato dal TS ha accanto `LICENSE-MIT`.
   - Le tabelle dei fili sono dati di interoperabilità presi da pyembroidery.
     Non sono contenuti presi dal software Brother (ADR 0002).
7. **Semantica JS riprodotta** in `ricuci-formats/src/binary.rs`, dove tocca i
   byte:
   - conversione a int32 e troncamenti come in JavaScript;
   - la fine dei dati come `Option`, al posto di −1;
   - `float32`;
   - UTF-8 con sostituzione dei caratteri invalidi (`from_utf8_lossy` segue
     la stessa regola WHATWG di `TextDecoder`).
8. **Scarti voluti dal TS** solo come eccezioni nei test, con il motivo. La
   prima: i fili PES v11 vengono dalla spec (`spec/formats/`), perché il TS
   v0.4.0 non legge l'header v11.
9. **Input non fidato.** I file arrivano dall'utente, anche nel browser.
   - Un lettore non va mai in panic.
   - Le allocazioni sono limitate dalla dimensione dell'input.
   - Ogni ciclo avanza.
   - Dove il JavaScript tronca, il Rust usa aritmetica `wrapping` o
     `checked`.

## Conseguenze

- Le conversioni del desktop e del web danno gli stessi byte del convertitore
  TS. La parità si prova con `cargo test`, senza Node.
- Un bug del TS corretto in Rust si vede subito: diventa un'eccezione con il
  motivo.
- I golden cambiano solo rigenerando dall'oracolo fissato. Cambiare oracolo
  vuol dire un nuovo ADR.
- Le note di pyembroidery e libembroidery restano anche sotto AGPL.
- La P4 legge i file con `ricuci_formats::read`. La P5 converte gli oggetti in
  `MachineDesign` prima di scrivere.

## Alternative scartate

- **Coordinate intere (`i32`)**: VP3 e PCS perderebbero la parità con il TS
  già in lettura.
- **Golden in JSON con `serde_json`**: una dipendenza in più per i soli test,
  e diff meno leggibili.
- **Chiamare la CLI TS nei test**: Node nel gate e nella CI. La CLI non stampa
  nemmeno i punti.
- **Data JEF dall'orologio nel core**: rompe il determinismo (ADR 0006) e il
  confronto dei byte.
