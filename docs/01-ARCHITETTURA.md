# 01 — Architettura

Scritto in P0, completato in P1 con il primo scheletro. Ogni scelta strutturale
rimanda al suo ADR.

## Panoramica

```mermaid
flowchart LR
  U[Utente] --> APP[ricuci-app<br/>egui + eframe]
  APP --> DOC[ricuci-doc<br/>modello e comandi]
  DOC --> ST[ricuci-stitch<br/>motore di punti]
  ST --> G[ricuci-geom<br/>geometria]
  DOC --> G
  APP --> F[ricuci-formats<br/>13 letture, 10 scritture]
  F --> DOC
  APP -.->|solo su scelta| AI[Provider IA<br/>Plus, chiave propria, locale]
  APP -.->|solo desktop| MCP[Server MCP]
```

Lo stesso codice gira in due modi (ADR 0003):

- **Desktop**: binario nativo (`eframe::run_native`), renderer wgpu.
- **Web**: `wasm32-unknown-unknown`, `eframe::WebRunner` su un canvas, WebGPU con
  WebGL come riserva. Pagina statica servita da trunk.

## Componenti

| Componente | Percorso | Responsabilità | Dipende da |
|---|---|---|---|
| `ricuci-geom` | `crates/ricuci-geom/` | `Vec2`, polilinee, Bézier, appiattimento, offset, intersezioni; poi booleane (P6) | solo `std` |
| `ricuci-stitch` | `crates/ricuci-stitch/` | Filza, colonna satin, riempimento, fermature, travel, quantizzazione (`spec/DIRETTIVE-MOTORE.md`) | `ricuci-geom`, solo `std` |
| `ricuci-formats` | `crates/ricuci-formats/` | Lettura e scrittura dei formati macchina, PES v11 compreso | `ricuci-doc` (tipi del disegno) |
| `ricuci-text` | `crates/ricuci-text/` | Font come dati non fidati (6 inclusi OFL), contorni dei glifi, crenatura, riga, arco e monogramma; elenchi delle librerie di font e impronte (P7) | `ricuci-geom`, `skrifa`, `sha1`, `sha2`, `serde_json` |
| `ricuci-doc` | `crates/ricuci-doc/` | Modello del documento: oggetti, parametri, fili, telaio; comandi con Annulla; generazione dei punti | `ricuci-geom`, `ricuci-stitch`, `ricuci-text` |
| `ricuci-app` | `crates/ricuci-app/` | Interfaccia: telaio, strumenti, pannelli, viste, i18n, impostazioni; unico crate che fa rete (font online, ADR 0021) | tutti i crate core, egui, eframe, rfd, ureq (desktop) |
| `xtask` | `xtask/` | Gate, build wasm, smoke, rigenerazione dei golden, controllo della stanza pulita | solo strumenti di sviluppo |

## Versioni (ADR 0009)

Fissate in P1 nel `Cargo.toml` di radice e in `Cargo.lock`.

| Componente | Versione |
|---|---|
| Rust (`rust-toolchain.toml`) | 1.99.1, con il target `wasm32-unknown-unknown` |
| eframe, egui, egui-wgpu, egui_kittest | 0.38.0 |
| wgpu (da egui-wgpu) | 30.0.2 |
| accesskit | 0.25.2 |
| wasm-bindgen (scaricato da trunk) | 0.2.130 |
| serde, serde_json | 1.0.230, 1.0.157 (`float_roundtrip`), dalla P5 per il file `.ric` (ADR 0014) |
| trunk, cargo-deny, gitleaks (strumenti) | 0.22.2, 0.20.2, 8.30.1 |

## Confini

Il gate (`cargo xtask gate`) controlla le dipendenze (`boundaries`), la build
wasm dei crate core e la stanza pulita (`clean-room`). Due regole passano in
review: niente I/O nei crate core, niente algoritmi in `ricuci-app` (ADR 0002,
ADR 0004).

- `ricuci-geom` e `ricuci-stitch` non hanno dipendenze esterne.
- Nessun crate core dipende da egui, eframe, wgpu o winit.
- Ogni crate core compila per `wasm32-unknown-unknown`.
- I crate core non fanno I/O: ricevono byte e valori, restituiscono byte e
  valori.
- `ricuci-app` non contiene algoritmi di punti o di formato.
- Nessun file del repository proviene dalla stanza sporca (ADR 0002).

## Motore di punti (P2)

- **API** (`crates/ricuci-stitch/src/lib.rs`):
  - funzioni: `running`, `satin_line` e `fill`;
  - parametri: `RunningParams`, `SatinParams` e `FillParams`, con i default
    del profilo tessuto 0;
  - risultato: `Result<Vec<StitchPoint>, StitchError>`.
- **Sequenza di ogni oggetto**: salto all'ingresso, punto di ingresso,
  fermatura iniziale, punti, fermatura finale.
- **Geometria** (`crates/ricuci-geom/`):
  - tipi: `Vec2`, `Path`, `Seg` e `Region`;
  - appiattimento delle Bézier con riduzione greedy (scarto ≤ 1,1 ×
    tolleranza);
  - polilinee, offset dei poligoni convessi, intersezioni;
  - `sin_cos_deg`.
- **Unità**:
  - nel modello mm `f64`, y verso l'alto;
  - in uscita decimi di mm interi, y verso il basso;
  - la conversione avviene solo in `StitchPoint::from_mm`.
- **Determinismo**: solo operazioni IEEE esatte (ADR 0010).
  - Hash di riferimento per i 15 casi in `tests/determinism.rs`.
  - Gli hash sono uguali su Windows nativo e su wasm.
- **Limiti degli input**, controllati prima di generare (errore
  `TooLarge` o `InvalidParameter`):
  - passo minimo `MIN_STEP_MM` (0,1);
  - tolleranza minima `MIN_TOLERANCE_MM` (0,01);
  - coordinate entro `MAX_COORDINATE_MM` (2000);
  - al massimo `MAX_STITCHES` punti stimati (1 000 000).
- **Prove**:
  - test di integrazione sui campioni `samples/pe11/` (lettore del blocco
    punti in `tests/common/`);
  - `cargo xtask preview` mette i punti di Ricuci accanto a quelli dei
    campioni.
- **Primo rilascio**:
  - regioni convesse senza buchi; le concave danno `ConcaveRegion` (P6);
  - satin solo lungo una linea.

## Formati macchina (P3)

- **API** (`crates/ricuci-formats/src/lib.rs`):
  - `Format`, con 13 formati leggibili (`READABLE`) e 10 scrivibili
    (`WRITABLE`); `Format::from_name` accetta estensione o nome del file;
  - `detect(&[u8])` riconosce VIP, ZHS, PEC, PES e VP3 dalla firma;
  - `read(Format, &[u8]) -> Result<MachineDesign, ReadError>`;
  - `write(Format, &MachineDesign, &WriteOptions) -> Result<Written,
    WriteError>`; `Written` porta i byte e gli avvisi (`WarningCode`);
  - `hoops`: catalogo dei telai per marca, controllo dell'ingombro;
    `geometry`: `center` e `translate`.
- **Disegno macchina** (`ricuci-doc::machine`, ADR 0011): `MachineDesign`
  con record, fili, telaio e testi del disegno. Coordinate `f64` in 0,1 mm,
  y verso il basso: VP3 e PCS sono più fini di 0,1 mm. Gli scrittori
  quantizzano.
- **Oracolo** (ADR 0005, ADR 0011): il convertitore TS v0.4.0, commit
  `34f4a49`. `cargo xtask golden` scrive i golden in
  `crates/ricuci-formats/tests/golden/`. I test confrontano ogni lettura
  (record, fili, telaio, estensione) e ogni scrittura (byte e avvisi).
  - Gli scarti voluti stanno in `tests/common/mod.rs` (`EXCEPTIONS`), ognuno
    con il motivo.
- **PES v11**: header, testi del disegno e fili dalla spec
  (`src/pes_v11.rs`); il TS v0.4.0 non li legge.
- **Semantica del TS riprodotta** in `src/binary.rs`: interi a 32 bit,
  arrotondamento di Python, `float32`, fine dei dati come `Option`.
- **Input non fidato**: un lettore non va in panic e non alloca più di
  quanto l'input giustifichi. `tests/robustness.rs` prova prefissi e
  mutazioni di ogni file del corpus.
- **Determinismo**: solo operazioni IEEE esatte (ADR 0010 esteso ai
  formati); niente orologio, la data JEF arriva da `WriteOptions::date`.
- **Codice di terzi**: molti moduli derivano da pyembroidery (MIT) e la
  tabella VIP da libembroidery (zlib); `NOTICE` conserva le note.
- **Strumenti**: `cargo xtask convert <in> <out>` e `cargo xtask
  preview-formats`.

## Anteprima e file (P4)

- **Mesh dei punti** (`crates/ricuci-app/src/mesh.rs`, ADR 0012): un
  `SegmentInstance` di 24 byte per segmento, in mm `f32` con y in su. È l'unico
  punto in cui l'anteprima converte i record macchina. Si costruisce una volta
  per disegno; un hash FNV nei test la tiene deterministica.
- **Renderer** (`src/render/`): un callback wgpu dentro il render pass di egui.
  - Il vertex shader espande ogni istanza in 12 vertici: segmento e pallino
    nella vista Punti, ombra e filo nella Realistica.
  - Il buffer delle istanze va sulla GPU solo a ogni nuova generazione del
    disegno; a ogni frame cambia un uniform di 64 byte.
  - Solo funzioni di WebGL2: stesso shader su desktop, WebGPU e WebGL.
- **Viste** (`src/view.rs`): Realistica (filo da 0,40 mm con volume, torsione,
  estremità ed ombra), Punti (linea, punti ago, salti tratteggiati), Contorni
  (percorso sottile; dalla P5 i contorni degli oggetti). Tasti 1, 2, 3.
- **Disegno aperto** (`src/document.rs`): `LoadedDesign` con il disegno
  letto, la mesh, il telaio e lo scostamento che lo centra. `open` e `save`
  lavorano su byte; il formato viene dall'estensione, poi dalla firma.
- **File** (`src/files.rs`): dialoghi `rfd` (thread sul desktop,
  `spawn_local` nel browser), trascinamento, download diretto nel browser,
  scrittura atomica sul desktop. Gli eventi arrivano all'app su un canale.
- **Camera** (`src/camera.rs`): zoom da 10 % a 6400 %. Gli scatti di zoom e
  «Adatta» si animano in 0,18 s, con il punto sotto il puntatore fermo; con
  `animation_time` di egui a zero lo zoom è immediato.
- **Misura** (`src/frame_stats.rs`, `src/bench.rs`): contatore in modalità
  sviluppo (`--dev`, `?dev`, build debug) e misura automatica (`--bench
  [file]`, `?bench`, `cargo xtask bench`).

## Editor (P5)

- **Documento** (`crates/ricuci-doc`, ADR 0013): `Document` con gli oggetti in
  ordine di cucitura. Un oggetto è una forma (nodi Auto, Curva, Angolo e
  parametri del punto) oppure un blocco di punti importato da un file macchina.
- **Comandi e Annulla**: un `enum Command`; ogni comando restituisce il suo
  inverso e tocca solo gli oggetti che cambia. `History` tiene 500 passi.
  Durante un gesto `preview` mostra il risultato senza registrarlo, `commit`
  lo registra come un solo passo.
- **Punti**: `StitchCache` rigenera solo gli oggetti la cui impronta (forma e
  parametri) è cambiata. `to_machine` concatena gli oggetti, con cambi
  colore, tagli e un budget di punti per l'intero documento. Ogni oggetto
  rifiutato porta il suo errore.
- **Import**: `from_machine` crea un blocco di punti per ogni blocco colore.
  È l'unico punto in cui le unità macchina diventano millimetri.
- **File nativo** `.ric` (ADR 0014): JSON con involucro (`format`, `version`,
  `saved_at`, `app`). Stesso documento, stessi byte. In lettura è un input
  non fidato: limiti, numeri finiti e una validazione completa.
- **App** (`crates/ricuci-app`, ADR 0015):
  - `Editor` (`src/editor/`) unisce documento, storia, cache, selezione e
    strumento attivo; sostituisce il `LoadedDesign` della P4;
  - strumenti sul telaio: Seleziona, Sposta, Linea, Colonna, Riempi, Forme,
    Nodi e Misura (`src/editor/{tools,draw,select,nodes,measure,overlay}.rs`);
  - pannelli agganciati e flottanti senza `egui_dock` (`src/panels/`). Il
    vetro sfocato è una texture a metà risoluzione con due passate
    (`src/render/glass.rs`);
  - pannello Proprietà e scheda Sequenza, Trama con player (`src/trama.rs`),
    palette comandi con un registro delle azioni (`src/actions.rs`,
    `src/palette.rs`);
  - icone: i tracciati del mockup disegnati con `epaint` (`src/icons/`).

## Geometria booleana e controllo cucitura (P6)

- **Booleane** (`crates/ricuci-geom/src/boolean.rs`, `boolean/snap.rs`,
  `offset.rs`; ADR 0016): unione, differenza, intersezione, offset e
  `stroke` su una griglia intera di 1/1024 mm, con predicati esatti in
  `i64` e `i128`.
  - Snap rounding a pixel caldi in due passate: gli incroci si calcolano una
    volta, esatti, e si arrotondano una volta; nessun ciclo fino a un punto
    fisso.
  - Gerarchia di riquadri per incroci e pixel; avvolgimento per facce del
    grafo planare.
  - Uscita canonica: stesso input, stessi byte.
  - Budget di lavoro per operazione: oltre il budget `TooComplex`, entro
    mezzo secondo circa; mai un blocco.
- **Oggetti** (`crates/ricuci-doc`, ADR 0017):
  - un riempimento ha contorni in più (Aggiungi o Togli: Anello, Unisci,
    Sottrai) e fori legati agli oggetti sopra;
  - copertura e area cucita in `src/area.rs`: area cucita = copertura meno le
    coperture degli oggetti sopra, ristrette del sormonto (0,4 mm);
  - un foro conta solo se il riquadro della sua copertura tocca il
    riempimento: spostare una forma lontana non ricalcola nulla;
  - automatici all'aggiunta (`src/auto.rs`): unione con un riempimento uguale
    che si tocca, altrimenti fori nei riempimenti sotto; un solo passo di
    Annulla.
- **Riempimento a zone** (`crates/ricuci-stitch/src/zones.rs`, `fill.rs`):
  - regioni concave e con buchi divise in zone monotone, una riga per
    intervallo;
  - spostamenti fra zone solo lungo i bordi o dentro zone non ancora cucite
    (grafo piccolo, imbuto, Dijkstra con `BinaryHeap`): non si vedono sul
    ricamo finito; mai un salto dentro un pezzo;
  - rinforzo per zona calcolato per righe (erosione con un disco);
  - un budget unico; oltre, `StitchError::TooLarge`.
  - Le forme convesse senza buchi seguono la strada di prima (P2).
- **Controllo cucitura** (`src/check.rs`, `order.rs`, `density.rs`):
  - sette regole, ognuna con la sua correzione come `Command` (un passo di
    Annulla) e un tetto di problemi per regola;
  - ordine con meno cambi colore senza invertire oggetti sovrapposti
    (Kahn, una coda per colore);
  - coperture e riquadri in `StitchCache`: il controllo non rifà le
    booleane a ogni modifica;
  - mappa densità: penetrazioni per cella da 1 mm, al massimo 2²⁰ celle.
- **Budget di lavoro** (ADR 0018): `Work` in `ricuci-geom`, budget del
  documento per l'esportazione e per il controllo in `ricuci-doc`; ogni
  risultato in cache carica il costo che aveva, così punti e controllo non
  dipendono dalla cache. Oltre il budget un oggetto resta senza punti e il
  controllo dice «Controllo incompleto».
- **App**: scheda Controllo (Esperto), card «Prima di ricamare» (Semplice),
  segnali numerati sul telaio, semaforo nella barra di stato, mappa densità
  (`src/panels/check.rs`, `src/density.rs`); avvisi di foro e unione con
  «Annulla»; Nodi sui contorni; Unisci e Sottrai.

## Lettering, appliqué e rete (P7)

- **Testo** (`crates/ricuci-text`, ADR 0019):
  - font letti con `skrifa`, come dati non fidati: al massimo 10 MB, limiti
    su glifi, punti e composti, DICT dei CFF al massimo 1 KiB; un lavoro a
    budget (`work.rs`) per ogni impaginazione; errori, mai panic;
  - altezza misurata sulla «H» (cima del contorno), crenatura dalle coppie
    di GPOS o `kern`, arco con le lettere ruotate sulla tangente, monogramma
    con l'iniziale centrale 1,4 volte più alta;
  - glifi mancanti saltati e segnalati; nessun font di ripiego.
- **Testo nel documento** (`crates/ricuci-doc/src/text.rs`,
  `fonts.rs`): `ObjectBody::Text` con il font per riferimento (incluso,
  scaricato con URL e SHA-256, locale con SHA-256), mai i byte nel `.ric`;
  `FontLibrary` dentro `StitchCache`; lettere che si toccano unite prima
  delle zone; «Converti in forme»; regole del controllo per testo piccolo,
  font mancante e lettere mancanti; al massimo 1000 testi e 40 000 lettere
  per documento.
- **Motore** (`crates/ricuci-stitch`): `satin_fill` (satin per zone, con la
  direzione scelta per zona), `blanket` (festone), `applique` (posa,
  imbastitura, bordo, con `Kind::Stop`).
- **Appliqué nel documento** (`crates/ricuci-doc/src/applique.rs`, ADR 0020):
  un tipo di punto delle forme chiuse; soste accese = `Command::Stop`, spente
  = cambio colore verso lo stesso filo; forma di taglio in SVG (`cut_svg`).
- **Rete** (`crates/ricuci-app/src/fonts_online/`, ADR 0021):
  - solo su clic, dopo il consenso per libreria (Google Fonts, Fontsource);
  - client nostro: `ureq` e `rustls` sul desktop, `fetch` nel browser;
    solo HTTPS, solo gli host della libreria, nessun reindirizzamento,
    niente cookie né Referer, una scadenza di 30 s, al massimo 10 MB;
  - indirizzi dei file ricostruiti dall'elenco (`catalog::library_file`),
    impronta controllata prima di leggere il font;
  - cache per impronta: cartella dati dell'app sul desktop, IndexedDB nel
    browser; «I miei caratteri» si caricano alla pagina Lettering.
- **App**: pagine a schermo intero `pages/lettering.rs` (tasto T) e
  `pages/applique.rs` (tasto P); cornici del monogramma adattate alle
  lettere; anteprime in una mesh assottigliata, ricostruita a ogni modifica.

## Flusso di un oggetto

1. L'utente disegna o modifica un oggetto. `ricuci-app` crea un comando.
2. `ricuci-doc` applica il comando al documento e lo registra per l'Annulla.
3. Per l'oggetto cambiato, `ricuci-doc` chiama `ricuci-stitch` con la geometria
   e i parametri. Il risultato è deterministico e si tiene in cache.
4. `ricuci-app` disegna i punti con wgpu e aggiorna il controllo cucitura.
5. All'esportazione, `ricuci-formats` quantizza (0,1 mm, y verso il basso) e
   scrive i byte. L'app li salva su file (desktop) o li scarica (web).

## Dati

- Nessun database. I dati sono file.
- **Disegno nativo**: file `.ric`, JSON (ADR 0014). Contiene oggetti e
  parametri, non solo punti.
- **Formati macchina**: PES, DST, JEF, EXP, VP3, HUS, VIP, ZHS e gli altri del
  convertitore (elenco esatto in P3).
- **Impostazioni e libreria**: file locali nella cartella dell'utente (desktop) o
  storage del browser (web).
- **Chiavi API dell'utente**: portachiavi del sistema sul desktop; solo sessione
  sul web, salvo scelta esplicita (ADR 0008).
- Date in UTC nei metadati.

## Deploy

| Ambiente | Dove | Come si aggiorna |
|---|---|---|
| Sviluppo | locale: `cargo run -p ricuci-app`, `trunk serve` | a ogni modifica |
| Test | CI GitHub Actions (Windows e Linux), quando l'utente crea il remote | a ogni push dell'utente |
| Produzione | desktop: installer per Windows, macOS e Linux; web: pagina statica su ricuci.app | release da tag, decise dall'utente |

Plus (endpoint IA, contenuti mensili) è un servizio separato, fuori da questo
repository (ADR 0007).

## Decisioni

Vedi il [registro degli ADR](adr/README.it.md).
