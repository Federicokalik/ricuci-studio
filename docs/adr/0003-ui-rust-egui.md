# ADR 0003 — UI in Rust con egui ed eframe, desktop e web dallo stesso codice

- **Stato**: Accettato (2026-12-13)
- **Data**: 2026-12-13

## Contesto

Il Brief (`docs/ui/mockup/Brief.dc.html`) vuole una web app e un'app desktop.
L'utente ha scelto Rust puro, veloce sia sul desktop sia nel browser
(2026-12-13). L'editor deve disegnare decine di migliaia di punti con zoom, pan
e simulazione. Il convertitore attuale usa Electron.

## Decisione

- La UI usa **egui** con **eframe** e il renderer **wgpu**.
- Lo stesso crate `ricuci-app` compila:
  - nativo, con `eframe::run_native`;
  - per `wasm32-unknown-unknown`, con `eframe::WebRunner` su un canvas. Nel
    browser wgpu usa WebGPU, con WebGL come riserva.
- I punti si disegnano con un callback wgpu personalizzato, non con widget o DOM.
- I pannelli agganciati e flottanti usano `egui_dock`.
- La build web usa trunk. La pagina è statica.
- Il mockup HTML è il riferimento per struttura, flussi e token
  (`docs/02-UI.md`), non per il codice.
- Le versioni si fissano in P1, dopo una prova: telaio vuoto nativo e web, testo
  con i font OFL, IME e accessibilità di base.

## Conseguenze

- Un solo linguaggio e un solo codice per desktop e web. Niente ponte JS.
- Prestazioni del disegno sotto controllo diretto (GPU).
- Nel browser tutto è dentro un canvas: niente SEO (non serve per l'app),
  accessibilità più debole che con il DOM, bundle wasm di qualche MB.
- Gli effetti del mockup (vetro sfocato) vanno rifatti o semplificati in egui.
- Il sito ricuci.app (Astro) resta separato; l'app web si pubblica accanto.

## Alternative scartate

- **Tauri 2 con frontend web (React o Svelte)**: due linguaggi e un ponte; il web
  richiede il core in wasm comunque. L'utente ha scelto Rust puro.
- **Electron**: pesante, e non dà una versione web dallo stesso codice nativo.
- **iced**: il target web è meno maturo di eframe.
- **Rendering interamente in DOM/SVG**: lento oltre qualche migliaio di punti.
