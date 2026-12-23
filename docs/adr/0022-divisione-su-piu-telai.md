# ADR 0022 — Divisione su più telai

- **Stato**: Accettato (2026-12-22, inizio della P8)
- **Data**: 2026-12-22

## Contesto

La P8 porta la divisione di un disegno più grande del telaio in parti, con
segni di allineamento (`docs/ROADMAP.md`, P8). La DoD chiede che i pezzi si
ricompongano entro 0,1 mm. Il mockup `docs/ui/mockup/MultiTelaio.dc.html`
mostra telaio, orientamento (Auto, Orizzontale, Verticale), sormonto,
taglio intelligente, segni di allineamento, imbastitura e ordine di
intelaiatura. Lo studio dei flussi (`docs/ricerca/flussi-pe-design.md` §9)
nota tre attriti: la griglia taglia gli oggetti dove capita, non c'è una guida
per riallineare il tessuto, non ci sono istruzioni per chi cuce.

- `Document::to_machine` applica già colori, tagli, soste e budget
  (`crates/ricuci-doc/src/export.rs`).
- Le booleane di `ricuci-geom` tagliano le aree in modo esatto (ADR 0016).
- Il riempimento parte dalla prima riga del proprio poligono
  (`crates/ricuci-stitch/src/fill.rs`): due pezzi tagliati di uno stesso
  riempimento avrebbero righe sfasate.

## Decisione

1. **Griglia**. Si parte dal riquadro dei punti del disegno. Il passo è il
   campo del telaio meno il sormonto; colonne e righe sono le minime che
   coprono il riquadro; le celle hanno la stessa misura e la griglia è
   centrata sul riquadro. Orientamento: Auto (meno parti; a parità,
   orizzontale), Orizzontale, Verticale (telaio ruotato di 90°). Sormonto da 0
   a 30 mm, 10 mm di default.
2. **Parte**. Ogni parte ha il centro del telaio al centro della sua cella.
   Lo spostamento della parte è un numero intero di 0,1 mm: un punto non
   tagliato torna al suo posto esatto. La parte è un `Document` traslato, con
   lo stesso telaio; si esporta con `to_machine` e le sue regole.
3. **Taglio intelligente** (acceso di default). Un oggetto va intero nella
   parte che contiene il centro del suo riquadro, se lì entra nel campo del
   telaio; altrimenti nella parte vicina dove entra. Un testo che non entra in
   nessuna parte si divide per lettere, ognuna intera. Si taglia solo ciò che
   non entra intero in nessun telaio. Spento: si taglia sulle linee della
   griglia.
4. **Taglio di un oggetto**.
   - Riempimento: intersezione dell'area con la cella allargata di metà della
     **giunzione** (0,5 mm per lato, valore nostro, da verificare nel run
     live). Le righe dei pezzi restano allineate a quelle dell'oggetto intero:
     il riempimento riceve un'ancora facoltativa delle righe; senza ancora si
     comporta come oggi (hash della P2 invariati).
   - Linea e colonna: il tracciato si taglia sulla linea di taglio, allungato
     di metà giunzione; i punti si rigenerano per pezzo.
   - Blocco di punti importato: ogni punto va alla parte che contiene il suo
     inizio; ai capi di ogni pezzo un fissaggio.
   - Appliqué: mai tagliato. Se non entra in nessun telaio, la divisione lo
     elenca come problema.
5. **Segni di allineamento** (accesi di default). Croci a punto corsa nella
   fascia di sormonto, due per ogni linea di taglio, alle stesse coordinate
   assolute nelle due parti vicine. In ogni parte si cuciono per primi, in un
   blocco colore proprio, seguiti da una sosta. Il primo punto di ogni croce è
   il suo centro: chi cuce posa l'ago sul segno già cucito prima di partire.
6. **Imbastitura** (opzione). Un rettangolo a punto lungo attorno al
   contenuto della parte, cucito per primo, prima dei segni.
7. **Ordine di intelaiatura**. Per righe, dal centro verso i lati. Ogni parte
   dice di quanto spostare il telaio rispetto alla precedente, in mm e con la
   direzione.
8. **Anteprima leggera**. Griglia, linee di taglio e assegnazione degli
   oggetti si calcolano dai riquadri, senza rigenerare punti: l'anteprima
   segue il cursore del sormonto. I punti delle parti si calcolano solo per
   esportare o inviare, con il budget dell'ADR 0018.
9. **Determinismo**. Stesso documento e stesse opzioni, stesse parti al bit
   (ADR 0006); solo operazioni esatte nel motore (ADR 0010).

## Conseguenze

- Il test della DoD ricompone le parti: oggetti interi identici, segni
  condivisi alle stesse coordinate, pezzi tagliati che coprono l'area
  originale, ogni punto di un blocco importato in una sola parte, parti in PES
  e DST rilette entro 0,1 mm.
- Il valore della giunzione e la posizione dei segni si verificano nel run
  live e, se servono dati, in S1.
- La scheda di lavoro (ADR 0024) e l'invio (ADR 0023) lavorano su una o più
  parti allo stesso modo.

## Alternative scartate

- **Divisione sui punti finali**: veloce, ma taglia ogni oggetto a metà riga,
  senza fissaggi e senza la possibilità di tenere gli oggetti interi.
- **Griglia libera spostata dall'utente**: il problema dello studio dei
  flussi (oggetti tagliati dove capita) resta all'utente; l'assegnazione
  per oggetto risolve il caso comune senza interazione.
- **Segni come soli salti, senza punti**: nessun segno visibile sul tessuto
  per riallineare il telaio.

## Emendamento (2026-12-23, run live della P8)

Punto 2, telaio ruotato. Quando la griglia usa il telaio ruotato di 90°
rispetto alla sua misura di catalogo (orientamento Auto, Orizzontale o
Verticale), ogni parte si ruota di 90° in senso orario dentro il telaio come
lo tiene la macchina, e il suo documento ha il telaio nella misura di
catalogo. Prima la parte restava nel campo ruotato (per esempio 180 × 130 su
un telaio 130 × 180) e contava sulla macchina per ruotarla: non tutte lo
fanno. La rotazione scambia le coordinate e un segno, quindi è esatta;
`Part::turned` la dichiara e `Part::to_design` la annulla. La prima
istruzione dice di intelaiare il tessuto con l'alto del disegno verso destra
del telaio. Gli spostamenti del telaio restano nel verso del disegno.
