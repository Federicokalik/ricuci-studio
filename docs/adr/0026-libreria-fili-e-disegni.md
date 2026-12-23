# ADR 0026 — Libreria dei fili e dei disegni

- **Stato**: Accettato (2026-12-23, inizio della P9)
- **Data**: 2026-12-23

## Contesto

La P9 porta la libreria dei fili, con gli equivalenti fra marchi, e quella dei
disegni (`docs/ROADMAP.md`, P9; mockup `docs/ui/mockup/Libreria.dc.html`).

- Oggi l'app ha 12 colori suoi (`ricuci-app/src/threads.rs`) e i cataloghi dei
  formati presi da pyembroidery, MIT (`ricuci-formats/src/charts/`). Nessun
  catalogo di marchi di filo.
- `Thread` del documento ha già colore, codice, descrizione, marca e catalogo
  (`ricuci-doc/src/machine.rs`).
- Decisione dell'utente del 2026-12-23: includere tutti i cataloghi di fili
  che si trovano e che la licenza permette di distribuire, per un programma il
  più fornito possibile. Nel browser la libreria dei disegni tiene copie dei
  file in IndexedDB.
- Ricuci Studio è AGPL-3.0-or-later (ADR 0007). I dati di altri progetti si
  possono includere se la loro licenza è compatibile: MIT, BSD, Apache-2.0,
  zlib, ISC, CC0, CC-BY-4.0, CC-BY-SA-4.0, GPL-3.0, AGPL-3.0.

## Decisione

1. **Crate nuovo `ricuci-threads`** (core: niente UI, niente I/O, solo `std`,
   compila per wasm). Contiene i cataloghi (marca, linea, fonte, licenza), le
   voci (codice, nome, colore sRGB), la conversione sRGB → CIELAB (D65) e la
   distanza CIEDE2000 in `f64`, con operazioni deterministiche (ADR 0010),
   `equivalents` (i fili più vicini di altri marchi, con la distanza) e
   `nearest` (il filo più vicino in un insieme, per esempio i fili posseduti).
2. **Fonti dei cataloghi.** In W0 un inventario dei cataloghi aperti, con la
   licenza verificata sulla fonte. L'elenco dei file da scaricare, con fonte,
   peso e licenza, va all'utente per il permesso. I file stanno in
   `data/threads/<fonte>/` con la loro licenza; `NOTICE` cita ogni fonte.
   `cargo xtask threads` genera le tabelle Rust; un test controlla che siano
   aggiornate. Un catalogo presente in più fonti si tiene una volta: vince la
   fonte con codici, nomi e colori e con la licenza più chiara. Mai dati da
   PE-DESIGN, da software Brother o da altri programmi commerciali (ADR 0002).
3. **I colori sono approssimati.** Il colore di un filo in un catalogo è una
   stima sullo schermo; l'equivalente fra marchi è calcolato da noi sulla
   distanza di colore e si mostra con la sua qualità («quasi uguale»,
   «vicino», «lontano»), mai come equivalenza ufficiale.
4. **Il mio cassetto.** I fili posseduti con quantità in rocchetti, «quasi
   finito» e lista della spesa; cataloghi importati dall'utente (`.gpl` e
   CSV), letti come dati non fidati con un tetto. Desktop: JSON nella cartella
   dati; browser: IndexedDB. La conversione in blocco e l'import SVG scelgono
   prima i fili posseduti.
5. **Libreria dei disegni.**
   - Desktop: cartelle scelte dall'utente, lette senza spostare né modificare
     i file; indice e miniature in `<dati>/libreria/`. La lettura gira in
     background (ADR 0029), non segue i collegamenti simbolici e ha limiti
     (profondità, numero di file, peso per file).
   - Browser: copie dei file in IndexedDB, con l'anteprima.
   - Dettaglio: misure, punti, colori, formato, macchine in cui entra
     (`compatibility`, ADR 0023), «Converti» e «Apri».

## Conseguenze

- I cataloghi aumentano il peso del bundle web: le tabelle sono compatte
  (codice, nome, colore) e il peso si misura in W0.
- Le licenze copyleft dei dati (GPL) restano compatibili con l'AGPL, ma vanno
  citate in `NOTICE` con la fonte.
- I nomi dei marchi servono solo a descrivere i cataloghi.

## Alternative scartate

- **Solo i cataloghi delle macchine e quelli importati**: niente licenze
  nuove, ma una libreria povera; l'utente vuole il programma più fornito
  possibile.
- **Cataloghi copiati dalle cartelle colori dei produttori**: dati senza una
  licenza che ne permetta la distribuzione.
- **Libreria dei disegni che copia i file in una cartella sua anche sul
  desktop**: doppioni e file fuori posto; l'utente tiene i ricami dove sono.
