# Ricuci Studio

Programma di ricamo completo, semplice come PE-Design e potente come Wilcom:
disegno vettoriale, lettering, generazione dei punti, tutte le marche. Nasce da
[Ricuci](https://ricuci.app), il convertitore universale. Rust, desktop e web
dallo stesso codice.

> **Stato:** P2 «Motore di punti v1» completata il 2026-12-14: filza, colonna
> satin e riempimento a righe, entro le tolleranze misurate sui campioni, con
> punti uguali al bit su desktop e wasm. Prossima fase: P3, formati in Rust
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
xtask/               gate, confini, stanza pulita, build web, smoke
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
| `cargo run -p ricuci-app` | Apre l'app nativa |
| `cargo xtask gate` | Tutti i controlli prima di una consegna |
| `cargo xtask wasm` | Bundle web in `dist/` con trunk |
| `cargo xtask smoke` | Apre l'app nativa e la chiude dopo pochi frame |
| `cargo xtask boundaries` | Solo il test dei confini fra crate |
| `cargo xtask clean-room` | Solo il controllo della stanza pulita |
| `cargo xtask preview` | Punti del motore accanto ai campioni, in `target/preview/` |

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
