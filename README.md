# Ricuci Studio

Programma di ricamo completo, semplice come PE-Design e potente come Wilcom:
disegno vettoriale, lettering, generazione dei punti, tutte le marche. Nasce da
[Ricuci](https://ricuci.app), il convertitore universale. Rust, desktop e web
dallo stesso codice.

> **Stato:** P8 «Produzione» completata il 2026-12-23: divisione su più
> telai con segni di allineamento, simulazione sui tessuti e scheda di lavoro
> A4, stampa di posizionamento 1:1 in PDF, invio su chiavetta o cartella con
> il controllo di compatibilità per marca, coda di produzione. Restano da fare
> le prove fisiche (carta, chiavetta, download). Prossima fase: P9, gestione
> (vedi [ROADMAP](docs/ROADMAP.md)).

## Come funziona, in breve

- Un disegno è fatto di **oggetti**: geometria vettoriale più parametri. I punti
  si generano dagli oggetti, sempre uguali per lo stesso input (ADR 0006).
- Il **motore di punti** e i **formati** sono librerie Rust senza UI, testate sui
  campioni di `samples/` (ADR 0004, 0005).
- L'**interfaccia** è egui: lo stesso codice gira sul desktop e nel browser via
  wasm (ADR 0003).
- Il repository è la **stanza pulita**: i comportamenti arrivano da spec in
  parole nostre, mai da codice altrui (ADR 0002).

## Struttura del repository

```text
crates/              crate del workspace cargo
  ricuci-geom/       geometria
  ricuci-stitch/     motore di punti
  ricuci-formats/    formati macchina
  ricuci-doc/        modello del documento e comandi
  ricuci-app/        interfaccia egui, nativa e web (font OFL in assets/fonts/)
xtask/               gate, confini, stanza pulita, build web, smoke, golden dei formati
web/                 pagina e configurazione di trunk per la build web
.github/workflows/   CI: gate su Windows e Linux, bundle web
spec/                spec comportamentali: punti, formati, direttive del motore
samples/pe11/        campioni PE-DESIGN 11 creati da noi, con note e misure
docs/                visione, architettura, UI, ADR, roadmap, piani
docs/ricerca/        studio dei 10 flussi di lavoro
docs/ui/mockup/      mockup UI v2 e token (sola lettura)
```

## Comandi

Servono Rust (la versione è in `rust-toolchain.toml`), trunk, cargo-deny e
gitleaks.

| Comando | Che cosa fa |
|---|---|
| `cargo run -p ricuci-app [-- file]` | Apre l'app nativa, con un ricamo se indicato |
| `cargo run -p ricuci-app -- --dev` | App con il contatore dei frame (`Ctrl+Shift+F` lo nasconde) |
| `cargo xtask bench [--runs N] [file]` | Misura gli fps (release, senza vsync) e stampa una tabella |
| `cargo xtask gate` | Tutti i controlli prima di una consegna |
| `cargo xtask wasm` | Bundle web in `dist/` con trunk; nella pagina `?dev`, `?bench` e `?gl` (solo WebGL) |
| `cargo xtask smoke` | Apre l'app nativa e la chiude dopo pochi frame |
| `cargo xtask boundaries` | Solo il test dei confini fra crate |
| `cargo xtask clean-room` | Solo il controllo della stanza pulita |
| `cargo xtask preview` | Punti del motore accanto ai campioni, in `target/preview/` |
| `cargo xtask convert <in> <out>` | Converte un file macchina in un altro formato |
| `cargo xtask preview-formats` | File letti da Ricuci accanto all'oracolo TS, in `target/preview/formats/` |
| `cargo xtask oracle` | Clona il convertitore TS fissato in `target/oracle/` (ADR 0011) |
| `cargo xtask golden` | Rigenera corpus e golden dei formati (servono Node e pnpm) |

## Scorciatoie dell'editor

| Tasti | Azione |
|---|---|
| V, H, R, S, F, U | Seleziona, Sposta, Linea, Colonna, Riempi, Forme |
| A, M | Nodi, Misura (solo in Esperto) |
| Invio, doppio clic | Chiude la linea in corso; Backspace toglie l'ultimo nodo, Esc annulla |
| Maiusc, Alt (Forme) | Quadrato o cerchio; dal centro |
| Ctrl (mentre disegni o sposti) | Aggancio alla griglia di 2,5 mm |
| Frecce, Maiusc+frecce | Sposta la selezione di 0,1 mm o di 1 mm |
| Ctrl+Z, Ctrl+Maiusc+Z | Annulla, Ripeti |
| Ctrl+N, Ctrl+O, Ctrl+S, Ctrl+Maiusc+S | Nuovo, Apri, Salva (`.ric`), Salva come |
| Ctrl+D, Ctrl+C, Ctrl+V, Ctrl+A, Canc | Duplica, Copia, Incolla, Seleziona tutto, Elimina |
| 1, 2, 3 | Viste Realistica, Punti, Contorni |
| Ctrl+K | Palette dei comandi |
| Ctrl+J | Unisci gli oggetti selezionati (Esperto) |
| Ctrl+Maiusc+C, D | Controllo cucitura, mappa densità |
| Doppio clic su un tratto (Nodi) | Aggiunge un nodo |
| Maiusc+E, Maiusc+P, Maiusc+T | Semplice/Esperto, pannelli agganciati/flottanti, tema |
| Ctrl+0, Ctrl++, Ctrl+− | Adatta, ingrandisci, riduci |

## Documentazione

| Documento | Argomento |
|---|---|
| [00-VISIONE](docs/00-VISIONE.md) | Problema, obiettivi, non-obiettivi, persone, principi |
| [01-ARCHITETTURA](docs/01-ARCHITETTURA.md) | Crate, confini, flusso, dati, deploy |
| [02-UI](docs/02-UI.md) | Schermate, principi dell'interfaccia, token |
| [ROADMAP](docs/ROADMAP.md) | Fasi con deliverable e Definition of Done |
| [CONVENTIONS](docs/CONVENTIONS.md) | Convenzioni di codice, test, git, licenze, segreti |
| [ORCHESTRAZIONE](docs/ORCHESTRAZIONE.md) | Divisione del lavoro fra coordinatore, subagenti e worker |
| [adr/](docs/adr/README.md) | Registro delle decisioni architetturali |
| [plans/](docs/plans/README.md) | Piani approvati delle fasi |
| [spec/DIRETTIVE-MOTORE](spec/DIRETTIVE-MOTORE.md) | Direttive per il motore di punti |
| [ricerca/flussi-pe-design](docs/ricerca/flussi-pe-design.md) | I 10 flussi studiati e le idee per Ricuci |

## Regole per chi lavora qui

Vedi [AGENTS.md](AGENTS.md).

## Licenza

[AGPL-3.0-or-later](LICENSE) (ADR 0007). I font inclusi sono OFL.
