# ADR 0016 — Booleane e offset in `ricuci-geom`

- **Stato**: Accettato (2026-12-19, con il piano della P6)
- **Data**: 2026-12-19

## Contesto

La P6 porta fori, unione di oggetti, riempimento su regioni concave e con buchi
e il controllo cucitura (`docs/ROADMAP.md`, P6). Tutti chiedono operazioni fra
aree: unione, differenza, intersezione, restringimento di un contorno.

- `ricuci-geom` usa solo `std` (ADR 0004) e solo operazioni esatte di IEEE 754
  (ADR 0010). Le librerie di booleane esistenti sono dipendenze esterne.
- Oggi `ricuci-geom` ha `inset_polygon` solo per i poligoni convessi
  (`src/polyline.rs:195`) e `Region { outer }` senza buchi (`src/lib.rs:311`).
- Le booleane in virgola mobile sbagliano sui casi limite: forme che si toccano
  in un punto, lati coincidenti, forme identiche. La DoD della P6 chiede test
  proprio su questi casi.
- Le coordinate del modello stanno entro `MAX_COORDINATE_MM` = 2000 mm
  (`ricuci-stitch`).

## Decisione

1. **Algoritmo nostro**, senza dipendenze: uno sweep a linea di scansione (stile
   Vatti o Martinez-Rueda). La scelta fra i due è della slice che lo scrive, con
   i vincoli di questo ADR.
2. **Griglia intera**. Ogni coordinata si arrotonda a 1/1024 mm (`GRID_MM`).
   - La moltiplicazione per una potenza di due è esatta; l'arrotondamento usa
     `round` (ADR 0010).
   - Predicati di orientamento e intersezioni in `i64` e `i128`: il risultato
     di un confronto non dipende da errori di arrotondamento.
   - Con 2000 mm le coordinate stanno sotto 2²²: i prodotti non traboccano.
   - I punti di intersezione si arrotondano alla griglia; lo sweep tiene conto
     dello spostamento (snap rounding).
3. **Tipi**:
   - `Ring`: anello chiuso come `Vec<Vec2>`, senza ripetere il primo punto;
   - `Piece { outer, holes }`: un'area connessa con i suoi buchi;
   - `Area { pieces }`: zero o più pezzi disgiunti;
   - `FillRule::{NonZero, EvenOdd}` per costruire un'area da anelli qualsiasi.
4. **Uscita canonica**: esterni in senso antiorario, buchi in senso orario
   (y verso l'alto); ogni anello comincia dal vertice più in basso, poi più a
   sinistra; buchi e pezzi in ordine di quel vertice; niente vertici
   collineari consecutivi né doppi. Stesso input, stessi byte, su ogni
   piattaforma.
5. **Operazioni**:
   - `Area::from_rings(rings, rule)`;
   - `union`, `difference`, `intersection`;
   - `offset(area, delta, miter_limit)`: `delta` positivo allarga, negativo
     restringe; giunti a mitra con limite, poi taglio smussato; nessuna
     trigonometria;
   - `stroke(polyline, half_width)`: l'area coperta da una colonna lungo un
     percorso aperto o chiuso;
   - `area()`, `contains(point)`, `is_empty()`, `bounds()`,
     `touches_or_overlaps(a, b)`.
6. **Casi limite garantiti dai test**: tocco in un punto, lati in comune, forme
   identiche, annidate (anche un buco dentro un buco), disgiunte, tratti
   collineari sovrapposti, anelli che si autointersecano (regola non-zero),
   area nulla. Il tocco in un punto non unisce due pezzi.
7. **Limiti per input non fidato**: al massimo 200 000 vertici per operazione e
   coordinate entro 2000 mm, altrimenti `BooleanError`. Tempo O((n + k) log n),
   con k intersezioni.
8. **`Region { outer, holes }`**: un pezzo da riempire, con i suoi buchi come
   percorsi. `holes` ha un default vuoto: le forme semplici vanno al motore
   come oggi, con la curva intera, e i loro punti non cambiano.

## Conseguenze

- Fori, unione, zone del riempimento e controllo cucitura usano le stesse
  operazioni, provate una volta sui casi limite.
- La griglia di 1/1024 mm (meno di un millesimo di millimetro) è molto sotto la
  quantizzazione dei punti (0,1 mm): non si vede nei file macchina.
- Le curve si appiattiscono prima di un'operazione: il risultato è fatto di
  segmenti. Un oggetto con contorni o fori si cuce dal poligono appiattito; uno
  semplice resta sulla curva (ADR 0017).
- Lo sweep va scritto e mantenuto da noi. I test sui casi limite e un test di
  hash lo proteggono.
- Se la colonna satin ha bisogno degli stessi offset, la funzione `offsets` del
  satin si sposta in `geom` invece di duplicarla.

## Alternative scartate

- **Crate esterno (`i_overlay`, `geo`, port di Clipper2)**: maturo, ma
  `ricuci-geom` usa solo `std` (ADR 0004) e non controlleremmo l'aritmetica
  (ADR 0010).
- **Booleane in `f64` con tolleranze**: più semplici da scrivere, ma i casi
  limite della DoD (tocco in un punto, lati coincidenti) diventano fragili e
  dipendenti dall'ordine dell'input.
- **Solo intervalli per riga (booleane in una dimensione nel riempimento)**:
  bastano per le righe, ma non per il restringimento di 0,4 mm, per il
  contatto fra oggetti né per l'area degli strati del controllo.
- **Aritmetica razionale esatta**: nessun arrotondamento, ma i numeri crescono
  a ogni intersezione e i tempi non sono prevedibili.
