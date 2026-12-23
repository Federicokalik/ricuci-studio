# ADR 0030 — Import SVG e forme di migliaia di vertici

- **Stato**: Accettato (2026-12-23, inizio della P9)
- **Data**: 2026-12-23

## Contesto

La P9 porta l'import di file SVG (tracciati e forme) e un motore che regge le
forme di migliaia di vertici (decisione dell'utente del 2026-12-22;
`docs/ROADMAP.md`, P6, P7 e P9).

- Nel workspace non c'è un parser SVG. `usvg` 0.51 (Apache-2.0 o MIT) legge
  SVG e lo semplifica in tracciati con trasformazioni applicate; senza le
  funzioni di default non porta testo né font di sistema.
- Il riempimento di un poligono convesso costa v² + 8v unità
  (`ricuci-stitch/src/fill.rs`, `polygon_work`) contro un budget di 100 M
  (ADR 0018): oltre circa 4400 vertici una forma resta senza punti. Anche i
  restringimenti di contorni da 5000 vertici e i riempimenti forati a vicenda
  da circa 1000 forme passano il budget.
- I punti devono restare deterministici e uguali a quelli di oggi (ADR 0006,
  0010, hash della P2).

## Decisione

1. **Parser `usvg`** senza le funzioni di default (niente testo, font,
   scrittura, svgz), se passa `cargo deny`, la build wasm e il peso del bundle
   in W0. Riserva: `roxmltree` + `svgtypes` e appiattimento delle curve nostro.
   Nessun accesso a file o rete: immagini e riferimenti esterni si ignorano.
2. **Conversione nel core** (`ricuci-doc::svg::import`, byte in ingresso,
   documento in uscita):
   - forme piene → riempimenti, con i fori;
   - tratti → filza sotto 1 mm di spessore, colonna satin sopra (con il suo
     spessore, fino al massimo della colonna);
   - colori → il filo più vicino della libreria, prima quelli posseduti
     (ADR 0026);
   - unità in mm (96 dpi per `px`), trasformazioni applicate, y verso l'alto
     (ADR 0006);
   - testi e immagini saltati con un avviso;
   - proposta di adattare il disegno al telaio.
   Limiti: peso del file, numero di elementi, vertici per forma, budget.
3. **Forme grandi**: il rientro dei poligoni convessi, i restringimenti dei
   contorni e quelli dei riempimenti forati usano algoritmi senza costo
   quadratico. Gli stessi ingressi danno gli stessi punti di oggi: gli hash
   della P2 e i test esistenti non cambiano. Dove un caso non si riesce a
   rendere identico, l'algoritmo di oggi resta sotto una soglia di vertici e
   quello nuovo vale sopra; la soglia è annotata nel codice e nel piano.
4. **Budget**: il costo dichiarato segue il costo reale dei nuovi algoritmi
   (ADR 0018); una forma di 20 000 vertici sta nel budget.

## Conseguenze

- Si importano loghi e disegni da Inkscape, Illustrator e simili; le forme
  grandi non restano più vuote.
- `usvg` aggiunge dipendenze (`roxmltree`, `svgtypes`, `kurbo`, già indiretto);
  il peso si misura in W0.
- I testi SVG vanno convertiti in tracciati nel programma d'origine, o rifatti
  col Lettering.

## Alternative scartate

- **Parser SVG nostro da zero**: CSS, `use`, trasformazioni e archi ellittici
  sono molti casi; `usvg` li risolve ed è mantenuto.
- **Alzare il budget**: le forme grandi resterebbero lente e il frame
  dell'editor anche.
- **Semplificare le forme grandi all'import** (meno vertici): cambia la forma
  che l'utente ha disegnato; resta un'opzione da proporre, non l'unica strada.
