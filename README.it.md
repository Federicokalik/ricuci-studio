<p align="center">
  <img src="docs/assets/logo-patch.png" alt="Il marchio di Ricuci Studio, ricamato come una patch sul denim" width="168">
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/wordmark-dark.svg">
    <img src="docs/assets/wordmark-light.svg" alt="Ricuci Studio" height="56">
  </picture>
</p>

<p align="center">
  Un programma di ricamo per macchine di ogni marca, dal disegno ai punti.
  Scritto in Rust; lo stesso codice gira sul desktop e nel browser.
</p>

<p align="center">
  <a href="https://github.com/Federicokalik/ricuci-studio/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/Federicokalik/ricuci-studio/actions/workflows/ci.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="Licenza: AGPL-3.0-or-later" src="https://img.shields.io/badge/license-AGPL--3.0--or--later-blue"></a>
  <a href="https://github.com/Federicokalik/ricuci-studio/releases"><img alt="Versione" src="https://img.shields.io/github/v/release/Federicokalik/ricuci-studio?include_prereleases&label=version"></a>
  <a href="rust-toolchain.toml"><img alt="Rust 1.99.1" src="https://img.shields.io/badge/rust-1.99.1-orange?logo=rust"></a>
  <img alt="Piattaforme: Windows, macOS, Linux, Web" src="https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux%20%7C%20Web-lightgrey">
  <img alt="Stato: alpha" src="https://img.shields.io/badge/status-alpha-red">
  <a href="https://github.com/Federicokalik/ricuci-studio/commits/main"><img alt="Ultimo commit" src="https://img.shields.io/github/last-commit/Federicokalik/ricuci-studio"></a>
  <a href="https://github.com/Federicokalik/ricuci-studio/issues"><img alt="Issue" src="https://img.shields.io/github/issues/Federicokalik/ricuci-studio"></a>
</p>

<p align="center">
  <a href="README.md">English</a> · <b>Italiano</b> ·
  <a href="https://federicokalik.github.io/ricuci-studio/">Demo web</a> ·
  <a href="https://github.com/Federicokalik/ricuci-studio/releases">Download</a> ·
  <a href="ROADMAP.it.md">Roadmap</a>
</p>

> **Stato: 0.0.10-alpha.** Il programma funziona dall'inizio alla fine, ma è
> giovane: aspettati qualche spigolo e tieni una copia dei tuoi file.
> L'interfaccia per ora è in italiano; inglese e altre lingue arrivano con la
> fase P11.

Ricuci Studio nasce da [Ricuci](https://ricuci.app), il convertitore
universale di file da ricamo.

## Screenshot

<table>
  <tr>
    <td><img src="docs/assets/screenshots/editor.png" alt="L'editor in vista realistica, con un disegno nel telaio di una Brother PE900"></td>
    <td><img src="docs/assets/screenshots/simulate.png" alt="Simulazione sul denim, con la scheda di lavoro A4 e il preventivo veloce"></td>
  </tr>
  <tr>
    <td align="center">Editor, vista realistica</td>
    <td align="center">Simulazione sul tessuto e scheda di lavoro</td>
  </tr>
  <tr>
    <td><img src="docs/assets/screenshots/library.png" alt="La libreria dei fili: 21 138 fili con gli equivalenti fra marchi"></td>
    <td><img src="docs/assets/screenshots/lettering.png" alt="Lettering ad arco con un carattere corsivo"></td>
  </tr>
  <tr>
    <td align="center">Libreria dei fili con gli equivalenti fra marchi</td>
    <td align="center">Lettering ad arco</td>
  </tr>
</table>

Il disegno mostrato viene dal corpus pubblico di test dei formati.

## Che cosa fa

- **Disegno**: oggetti vettoriali (linee, colonne satin, riempimenti, forme)
  con i loro parametri; i punti si generano dagli oggetti, sempre uguali per lo
  stesso input.
- **Lettering e monogrammi**, con font inclusi e font da librerie online, in
  riga o ad arco.
- **Appliqué** guidato passo per passo.
- **Controllo cucitura** prima di ricamare, con mappa della densità e
  correzioni automatiche.
- **File macchina**: legge 13 formati e ne scrive 10 (PES, DST, JEF, EXP, VP3,
  HUS, XXX, PEC, SEW, SHV, VIP, ZHS, PCS), con il controllo di compatibilità per
  ogni macchina.
- **Produzione**: divisione di un disegno grande su più intelaiature,
  simulazione sul tessuto, scheda di lavoro e stampa di posizionamento 1:1,
  invio dei file su chiavetta USB, coda di produzione.
- **Gestione**: primo avvio con 179 modelli di macchina, libreria di 21 138
  fili da 77 cataloghi con gli equivalenti fra marchi, conversione in blocco
  con rapporto, cronologia delle versioni con confronto e ripristino, import
  SVG.
- **Desktop e web** dallo stesso codice; il lavoro pesante gira fuori dal
  thread dell'interfaccia (un Web Worker nel browser).

## Provalo

- **Nel browser**: apri la [demo web](https://federicokalik.github.io/ricuci-studio/).
  Tutto resta nel tuo browser; il programma usa la rete solo quando lo chiedi
  tu (per esempio per scaricare un font).
- **Sul computer**: scarica l'archivio del tuo sistema da
  [Releases](https://github.com/Federicokalik/ricuci-studio/releases),
  estrailo e avvia `ricuci-app`. I binari non sono ancora firmati:
  - Windows: SmartScreen può avvisare; scegli «Ulteriori informazioni», poi
    «Esegui comunque»;
  - macOS: aprilo con il clic destro, «Apri», oppure esegui una volta
    `xattr -d com.apple.quarantine ricuci-app`;
  - Linux: `chmod +x ricuci-app` se serve.

## Compilare dai sorgenti

Serve Rust (la versione è fissata in `rust-toolchain.toml`). Per la build web
serve [trunk](https://trunkrs.dev); per il gate completo anche `cargo-deny` e
`gitleaks`.

| Comando | Che cosa fa |
|---|---|
| `cargo run -p ricuci-app [-- file]` | Apre l'app nativa, con un ricamo se indicato |
| `cargo run -p ricuci-app -- --dev` | App con il contatore dei frame (`Ctrl+Shift+F` lo nasconde) |
| `cargo xtask gate` | Tutti i controlli prima di una consegna: fmt, clippy, test, wasm, confini, stanza pulita, SPDX, licenze, segreti |
| `cargo xtask wasm` | Bundle web in `dist/` con trunk; nella pagina `?dev`, `?bench` e `?gl` (solo WebGL) |
| `cargo xtask smoke` | Apre l'app nativa e la chiude dopo pochi frame |
| `cargo xtask bench [--runs N] [file]` | Misura gli fps (release, senza vsync) |
| `cargo xtask convert <in> <out>` | Converte un file macchina in un altro formato |
| `cargo xtask boundaries` | Solo le regole di dipendenza fra crate |
| `cargo xtask logo` | Il logo di questo README, in `docs/assets/` |

Alcuni test leggono campioni privati (`samples/`) che non sono in questo
repository: senza di loro si saltano, con una nota.

## Repository

```text
crates/              il workspace cargo
  ricuci-geom/       geometria: tracciati, booleane, offset
  ricuci-stitch/     motore di punti
  ricuci-formats/    formati macchina, modelli di macchina, conversione in blocco
  ricuci-doc/        modello del documento, comandi, file .ric, versioni, import SVG
  ricuci-text/       lettering: font e composizione
  ricuci-threads/    cataloghi dei fili e confronto dei colori
  ricuci-print/      schede di lavoro e stampa in PDF
  ricuci-jobs/       lavoro fuori dal thread dell'interfaccia
  ricuci-worker/     il Web Worker della build per il browser
  ricuci-app/        interfaccia egui, nativa e web
xtask/               gate, controlli, build web, strumenti
web/                 pagina e configurazione di trunk della build web
data/                modelli di macchina e cataloghi dei fili, con le fonti
docs/                visione, architettura, UI, convenzioni, ADR
.github/workflows/   CI su Linux, Windows e macOS; release; demo web
```

## Documentazione

| Documento | Argomento |
|---|---|
| [Visione](docs/00-VISIONE.md) · [en](docs/en/vision.md) | Problema, obiettivi, non-obiettivi, persone, principi |
| [Architettura](docs/01-ARCHITETTURA.md) · [en](docs/en/architecture.md) | Crate, confini, flusso, dati |
| [UI](docs/02-UI.md) · [en](docs/en/ui.md) | Schermate, principi dell'interfaccia, token |
| [Convenzioni](docs/CONVENTIONS.md) · [en](docs/en/conventions.md) | Codice, test, git, licenze, segreti |
| [ADR](docs/adr/README.it.md) | Le decisioni architetturali |
| [Roadmap](ROADMAP.it.md) | Fasi fatte e prossime |
| [AGENTS.it.md](AGENTS.it.md) | Regole per agenti e contributori, e come si costruisce il progetto |
| [CONTRIBUTING.it.md](CONTRIBUTING.it.md) | Come contribuire |
| [SECURITY.it.md](SECURITY.it.md) | Come segnalare una vulnerabilità |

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
| L, Ctrl+, | Libreria, Impostazioni |
| Ctrl+J | Unisci gli oggetti selezionati (Esperto) |
| Ctrl+Maiusc+C, D | Controllo cucitura, mappa densità |
| Doppio clic su un tratto (Nodi) | Aggiunge un nodo |
| Maiusc+E, Maiusc+P, Maiusc+T | Semplice/Esperto, pannelli agganciati/flottanti, tema |
| Ctrl+0, Ctrl++, Ctrl+− | Adatta, ingrandisci, riduci |

## Come si costruisce

Ricuci Studio lo costruisce un maintainer con agenti di IA: Claude Code
coordina, Codex e OpenCode lavorano su slice separate, e ogni fase si chiude
con una review e un run live. Metodo, regole e stanza pulita sono in
[AGENTS.it.md](AGENTS.it.md) e negli ADR 0001 e 0002.

## Licenza

[AGPL-3.0-or-later](LICENSE) (ADR 0007). Le parti di terzi conservano le loro
licenze: font con la SIL Open Font License, cataloghi dei fili con la GPL,
tabelle dei formati con la MIT. Vedi [NOTICE](NOTICE).
