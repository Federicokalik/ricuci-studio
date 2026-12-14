# ADR 0010 — Aritmetica deterministica nel motore di punti

- **Stato**: Accettato (2026-12-14, con il piano della P2)
- **Data**: 2026-12-14

## Contesto

L'ADR 0006 chiede punti uguali al bit su ogni piattaforma: desktop Windows,
macOS e Linux, e il browser (`wasm32-unknown-unknown`). I test di hash della
P2 (`docs/plans/P2-motore-punti.md`) e i confronti fra web e desktop dipendono
da questa garanzia.

Le operazioni di base di IEEE 754 (`+ − × ÷`, radice quadrata) danno lo stesso
risultato ovunque. Le funzioni trascendenti di `std` (`sin`, `cos`, `atan2`,
`exp`, `powf`, …) invece chiamano la libreria matematica della piattaforma:
MSVC, glibc, la libm del target wasm. Queste librerie possono differire
nell'ultimo bit. Dopo la quantizzazione a 0,1 mm basta un bit per spostare un
punto quando il valore cade su un mezzo decimo. Allora l'hash cambia.

## Decisione

- In `ricuci-geom` e `ricuci-stitch` si usano solo operazioni che IEEE 754
  definisce esatte: `+`, `−`, `×`, `÷`, `sqrt`, `floor`, `ceil`, `round`,
  `trunc`, `abs`, `min`, `max`, `rem_euclid`, i confronti e le conversioni.
- Sono vietati i metodi di `f64` e `f32` che dipendono dalla libm: le funzioni
  trigonometriche e iperboliche, gli esponenziali, i logaritmi, `powf`, `powi`,
  `cbrt`, `hypot` e `mul_add`.
- Il seno e il coseno vengono da `ricuci_geom::sin_cos_deg`:
  - valori esatti sui multipli di 90°;
  - altrove un polinomio a coefficienti fissi, calcolato con il metodo di
    Horner, cioè solo con `+` e `×`.
- Gli angoli fra tratti si confrontano con il prodotto scalare e il prodotto
  vettoriale, mai con `atan2`.
- L'ordine dell'output non dipende da `HashMap` o `HashSet`, né da thread.
  Niente parallelismo nel motore.
- Imposizione:
  - `crates/ricuci-geom/clippy.toml` e `crates/ricuci-stitch/clippy.toml`
    elencano i metodi vietati in `disallowed-methods`;
  - il passo clippy del gate (`-D warnings`) li rifiuta.
- I test di hash fissano un valore di riferimento per ogni caso. La CI su
  Windows e Linux li confronta. Il confronto nel browser arriva con la P4.

## Conseguenze

- Lo stesso disegno dà gli stessi byte sul desktop e nel web. I test di hash
  sono stabili.
- Le funzioni geometriche che servono un angolo ricevono seno e coseno già
  calcolati, oppure un versore.
- `sin_cos_deg` ha un errore massimo dichiarato e testato, di circa 1e-15. Non
  è identico a `f64::sin_cos`, ma è uguale su ogni piattaforma.
- Un algoritmo nuovo che volesse `atan2` o `exp` va riscritto con operazioni
  esatte, oppure con una funzione propria in `ricuci-geom`, come per il seno.
- Il vincolo vale solo per i crate del motore. `ricuci-app` e gli altri crate
  restano liberi: lì i risultati non finiscono nei file macchina.

## Alternative scartate

- **Libm di piattaforma, con tolleranza nei test**: i test resterebbero verdi,
  ma i file esportati potrebbero differire fra web e desktop. L'ADR 0006 lo
  vieta.
- **Crate `libm` (port di musl) come dipendenza**: è deterministico, ma
  `ricuci-geom` e `ricuci-stitch` usano solo `std` (ADR 0004).
- **Aritmetica in virgola fissa in tutto il motore**: è più lenta da scrivere e
  da leggere. Le operazioni esatte di IEEE bastano.
