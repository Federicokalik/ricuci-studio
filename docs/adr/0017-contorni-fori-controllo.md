# ADR 0017 — Contorni, fori legati, unione, zone e controllo cucitura

- **Stato**: Accettato (2026-12-19, con il piano della P6)
- **Data**: 2026-12-19

## Contesto

La P6 porta fori e unione automatici, il riempimento su regioni concave e con
buchi e il controllo cucitura con correzione in un clic (`docs/ROADMAP.md`,
P6).

- Oggi un oggetto è una sola forma con i suoi parametri
  (`ObjectBody::Shape { shape, stitch }`, ADR 0013). Il riempimento rifiuta le
  forme concave (`ricuci-stitch/src/fill.rs:32`).
- Il mockup (`docs/ui/mockup/Main.dc.html`):
  - aggiungendo una forma sopra un'altra, fa il foro sotto con 0,4 mm di
    sormonto, oppure unisce gli oggetti con lo stesso filo e lo stesso punto;
    avvisa e permette Annulla (`:570`–`:586`);
  - il foro resta legato alla forma sopra (`holes: [id]`);
  - due interruttori, «Fori sotto le sovrapposizioni» e «Unisci oggetti
    uguali» (`:769`);
  - il controllo elenca le regole con una correzione ciascuna e «Correggi
    tutto» (`:458`–`:487`).
- Decisioni dell'utente del 2026-12-19: automatici come nel mockup, accesi nei
  disegni nuovi; in più mappa densità, forma Anello, Unisci e Sottrai in
  Esperto.
- Le booleane vengono dall'ADR 0016.

## Decisione

1. **Contorni di un oggetto**. `ObjectBody::Shape` riceve
   `contours: Vec<Contour>`, con `Contour { shape, role }` e
   `ContourRole::{Add, Cut}`.
   - Copertura = (forma ∪ contorni Add) − contorni Cut.
   - Contorni solo sul riempimento. Un comando che dà un satin o una linea a
     un oggetto con contorni è rifiutato, con il motivo.
   - Anello = ellisse con un contorno Cut. Unisci = contorni Add. Sottrai = la
     forma sopra diventa un contorno Cut della forma sotto.
   - Ogni contorno si modifica con Nodi: `NodeHit` riceve `contour`
     (`None` = forma principale).
2. **Fori legati**. `ObjectBody::Shape` riceve `knockouts: Vec<ObjectId>`,
   solo su un riempimento.
   - Area cucita = copertura − ⋃ copertura degli oggetti legati, ristretta di
     `DocSettings::overlap_mm` (0,4 mm). Il riempimento sotto arriva 0,4 mm
     sotto il bordo della forma sopra.
   - Copertura di un satin = `stroke` del percorso con mezza larghezza. Una
     linea non copre.
   - Il legame è vivo: se la forma sopra si sposta o cambia, il foro la segue.
     Un id che non esiste più, o un oggetto che non sta sopra, si ignora.
   - Un satin sotto non si buca nella P6.
3. **Automatici**: `DocSettings::{auto_holes, auto_merge}`.
   - Accesi in `Document::new()`; spenti nei disegni importati; spenti se il
     campo manca in un `.ric` della P5.
   - All'aggiunta di una forma, `auto::on_add` del core decide:
     - unione, se un riempimento con lo stesso filo e gli stessi parametri la
       tocca o la sovrappone;
     - altrimenti fori legati nei riempimenti sotto che sovrappone.
   - L'app esegue l'aggiunta e la conseguenza in un solo `Batch`: un passo di
     Annulla, con l'avviso e il pulsante «Annulla».
4. **Punti di un riempimento con contorni o fori**:
   - si calcola l'area cucita (ADR 0016); ogni pezzo diventa una
     `Region { outer, holes }`;
   - i pezzi si cuciono in ordine fisso; fra due pezzi un salto, con un taglio
     sopra `trim_jump_mm`;
   - senza contorni e senza fori la strada è quella di oggi, con la curva
     intera: i punti non cambiano;
   - la chiave della cache dei punti include l'area cucita, quindi anche la
     forma degli oggetti legati.
5. **Zone del riempimento** (`ricuci-stitch`).
   - Su ogni riga si calcolano gli intervalli dentro la regione, buchi
     compresi.
   - Intervalli collegati fra righe vicine formano una zona; in una zona ogni
     riga ha un solo intervallo.
   - Ordine delle zone deterministico, dalla più vicina all'ingresso.
   - Fra due zone lo spostamento resta dentro la regione, lungo i contorni,
     con punti da 2,5 mm che le righe successive coprono. Dentro un pezzo
     connesso non c'è mai un salto.
   - Il rinforzo si fa per zona, con il contorno ristretto (`offset`).
   - `StitchError::ConcaveRegion` non esce più; la variante si toglie alla
     chiusura della P6.
   - I campioni a «C» e ciambella (S1) fissano le tolleranze.
6. **Satin lunghi**: `SatinParams::split_mm: Option<f64>`. Un punto più lungo
   del valore si spezza con una penetrazione in mezzo, sfalsata a punti
   alterni. Nessuna casualità. Con `None` i punti non cambiano.
7. **Controllo cucitura**: una funzione pura del core,
   `check(doc, output, cache) -> Vec<Issue>`.
   - `Issue` porta la regola, la gravità, gli oggetti, un punto sul telaio, i
     numeri per il testo e la correzione come `Command`.
   - Una correzione è un passo di Annulla. «Correggi tutto» è un `Batch` delle
     correzioni applicabili.
   - Regole e soglie (valori nostri, da verificare con S1):

   | Regola | Quando | Gravità | Correzione |
   |---|---|---|---|
   | Strati sovrapposti | due riempimenti sovrapposti, o tre strati di riempimento o satin, su più di 4 mm² oltre il sormonto | avviso; errore con tre strati | fori legati nei riempimenti sotto |
   | Satin troppo largo | larghezza oltre 7,0 mm senza `split_mm` | avviso | `split_mm` = 7,0 |
   | Salto senza taglio | salti consecutivi per più di 7,0 mm senza taglio | avviso | taglio prima del salto |
   | Cambi colore evitabili | esiste un ordine con meno cambi che non inverte oggetti sovrapposti | avviso | riordino |
   | Fuori telaio | un punto fuori dal telaio | errore | centrare il disegno, se ci sta |
   | Oggetti uguali separati | riempimenti con stesso filo e stessi parametri che si toccano, senza oggetti sovrapposti in mezzo | informazione | unione |
   | Oggetto senza punti | il motore rifiuta l'oggetto, anche per il budget del documento | errore | nessuna; il testo dice perché |

   - Una regola senza correzione spiega il motivo, come ogni comando spento
     (ADR 0015).
   - L'ordine con meno cambi colore (`order::optimal_order`) non inverte mai
     due oggetti sovrapposti. Lo usano anche la Sequenza e il suo pulsante.
8. **Mappa densità**: `density_grid(output, cell_mm)` conta le penetrazioni per
   cella (1 mm). Soglie nostre per verde, giallo e rosso. L'app la disegna
   sopra il telaio.
9. **Comandi nuovi**, ognuno con l'inverso e il suo test (ADR 0013):
   `SetContours`, `SetKnockouts`, `SetSettings`, `SetBlockPoints`.
10. **File `.ric`**: i campi nuovi hanno un default e la versione resta 1
    (ADR 0014: campi in più nella stessa versione maggiore). Un'app della P5
    apre un file della P6 ma perde contorni e fori legati.
11. **Forme**: Cuore, Stella e Anello fra le Forme. Cuore e Stella sono
    concavi: ora si riempiono.

## Conseguenze

- L'oggetto resta la fonte di verità (ADR 0006): fori e unioni non distruggono
  la geometria. Annulla, Nodi e lo spostamento funzionano come prima.
- I punti di un riempimento dipendono anche dagli oggetti legati sopra. La
  cache lo sa; il trascinamento ricalcola solo gli oggetti legati a quello che
  si muove.
- Il controllo si ricalcola a ogni nuova generazione del documento; il costo va
  misurato nel run live.
- Le soglie del controllo, il sormonto e la regola dei tagli sono stime: S1 le
  verifica.
- `ConcaveRegion` resta nel tipo degli errori fino alla chiusura della P6 per
  non rompere l'app durante le ondate.
- Il riordino della Sequenza della P5 poteva portare sopra un oggetto che stava
  sotto: ora usa l'ordine del core.

## Alternative scartate

- **Fori e unioni distruttivi** (la geometria cambia una volta per tutte):
  semplici da cucire, ma il foro non segue più la forma sopra e un'unione non
  si modifica più per parti.
- **Più forme per oggetto con la sola regola non-zero**: niente ruolo per
  contorno, ma il verso dei nodi deciderebbe fra foro e unione, e uno
  specchio o un disegno al contrario lo cambierebbero.
- **Controllo nell'app**: più vicino all'interfaccia, ma le regole non si
  proverebbero senza egui e un agente IA (ADR 0008) non potrebbe usarle.
- **Unione automatica anche per satin e linee**: nel mockup c'è, ma cucire due
  colonne in una passata è un problema di percorso, non di area. Resta per
  dopo.
