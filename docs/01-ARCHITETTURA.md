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
| `ricuci-doc` | `crates/ricuci-doc/` | Modello del documento: oggetti, parametri, fili, telaio; comandi con Annulla; generazione dei punti | `ricuci-geom`, `ricuci-stitch` |
| `ricuci-app` | `crates/ricuci-app/` | Interfaccia: telaio, strumenti, pannelli, viste, i18n, impostazioni | tutti i crate core, egui, eframe, egui_dock |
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
| egui_dock | 0.23.0, da aggiungere in P5 |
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
- **Disegno nativo**: formato deciso in P5 con un ADR. Contiene oggetti e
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

Vedi il [registro degli ADR](adr/README.md).
