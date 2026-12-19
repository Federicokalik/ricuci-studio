# ADR 0013 — Modello del documento, comandi e Annulla

- **Stato**: Accettato (2026-12-19, con il piano della P5)
- **Data**: 2026-12-19

## Contesto

La P5 deve disegnare da zero e modificare oggetti, con Annulla e Ripeti
(`docs/ROADMAP.md`, P5). L'ADR 0006 fissa i principi: l'oggetto è la fonte di
verità, i punti sono derivati e deterministici, ogni modifica passa da un
comando, esiste il «blocco di punti» per i file importati.

- `ricuci-doc` contiene solo il disegno macchina della P3
  (`crates/ricuci-doc/src/machine.rs`).
- Il motore (`ricuci-stitch`) ha tre generatori: `running`, `satin_line`,
  `fill`. Ognuno restituisce la sequenza completa di un oggetto (salto
  all'ingresso, fermature). `fill` rifiuta le regioni concave fino alla P6.
- La geometria (`ricuci-geom`) ha `Path` con segmenti dritti e cubici.
- Il mockup (`docs/ui/mockup/Main.dc.html`) disegna con nodi Auto, Curva e
  Angolo; la tangente Auto è (successivo − precedente) / 6.
- Il campione 17 mostra che l'angolo del riempimento ruota con l'oggetto
  (`ricuci-stitch`, correzioni della spec).
- `spec/stitches/00-comune.md`: fra due oggetti dello stesso colore distanti
  c'è un salto lungo con un taglio.
- Il file nativo (ADR 0014) e un futuro server MCP (ADR 0008) leggono e
  scrivono lo stesso modello.

## Decisione

1. **Documento**: `Document { objects, hoop, info, settings, next_id }`.
   - Gli oggetti sono in ordine di cucitura.
   - Unità del modello: mm `f64`, y verso l'alto (ADR 0006).
2. **Oggetto**: `Object { id, name, thread, body }`.
   - `ObjectId(u64)`, dato da un contatore del documento (`next_id`): mai
     casuale, mai riusato.
   - `ObjectBody::Shape { shape, stitch }`: geometria vettoriale più
     parametri.
   - `ObjectBody::StitchBlock { points, color_change_at }`: punti importati
     da un file macchina, in mm con y verso l'alto, con i comandi `Stitch`,
     `Jump`, `Trim`, `Stop`; `color_change_at` è la posizione del cambio
     colore che apriva il blocco nel file.
   - `thread: Option<Thread>` (il `Thread` di `machine.rs`). `None` solo per i
     blocchi di un file senza colori (DST, EXP): l'anteprima usa
     `FALLBACK_PALETTE`, l'esportazione lascia la lista dei fili vuota come
     nel file.
3. **Geometria**: `Shape { nodes: Vec<Node>, closed }`.
   - `Node { pos, kind }` con `NodeKind::Auto`, `NodeKind::Curve {
     handle_in, handle_out }` (maniglie relative al nodo) e
     `NodeKind::Corner`.
   - Tangente di un nodo Auto: (successivo − precedente) / 6; agli estremi di
     una forma aperta il nodo stesso al posto di quello che manca.
   - `Shape::to_path()` dà un `ricuci_geom::Path`; due nodi Corner danno un
     segmento dritto, gli altri un cubico. Solo `+ − × ÷` (ADR 0010).
   - Rettangolo, ellisse e poligono si creano come nodi
     (`Shape::rect`, `Shape::ellipse` con `KAPPA`, `Shape::polygon`): dopo
     sono forme come le altre.
4. **Tipo di punto**: `StitchSpec::Running(RunningParams)`,
   `StitchSpec::Satin(SatinParams)`, `StitchSpec::Fill(FillParams)`.
   - Fill solo su forme chiuse. Running e Satin su forme aperte e chiuse.
   - Un comando che dà un tipo non ammesso fallisce.
5. **Comandi**: `enum Command`, con `apply(&self, &mut Document) ->
   Result<Command, CommandError>` che restituisce il comando inverso.
   - Se il comando fallisce il documento non cambia.
   - Varianti: `AddObjects { index, objects }`, `RemoveObjects { ids }`,
     `Transform { ids, op }`, `SetNodes { id, nodes, closed }`,
     `SetStitch { ids, stitch }`, `SetThread { ids, thread }`,
     `Rename { id, name }`, `Reorder { order }`, `SetHoop { hoop }`,
     `ReplaceObjects { objects }`, `Batch(Vec<Command>)`.
   - **L'inverso ripristina i valori esatti**: per ogni modifica della
     geometria o dei parametri l'inverso è la copia degli oggetti di prima
     (`ReplaceObjects`), mai l'operazione contraria (spostare di +d e poi di
     −d non ridà sempre gli stessi `f64`).
   - `CommandKind` dà l'etichetta del passo come enum; l'app la traduce.
6. **Trasformazioni**: si applicano ai nodi; l'oggetto non tiene una
   trasformazione propria.
   - `TransformOp::Translate(Vec2)`, `Scale { center, sx, sy }`,
     `Rotate { center, deg }`, `Mirror { axis, center }`. L'operazione
     resta esplicita: l'angolo del riempimento si aggiorna senza ricavarlo
     da una matrice (niente `atan2`, ADR 0010).
   - La rotazione usa `ricuci_geom::sin_cos_deg`. Le maniglie di un nodo
     Curve si trasformano con la parte lineare.
   - La rotazione somma il proprio angolo all'angolo del riempimento; lo
     specchio, orizzontale o verticale, lo porta a 180° − angolo. L'angolo
     resta in [0, 180).
   - La scala non cambia densità, passo, larghezza della colonna né angolo.
   - Un blocco di punti si sposta, ruota e specchia. La scala fallisce
     (`CommandError::ScaleStitchBlock`): cambierebbe la densità dei punti.
7. **Storia**: `History`.
   - `execute`, `undo`, `redo`; il passo porta il comando, il suo inverso e
     il `CommandKind`. Annulla applica l'inverso; Ripeti riapplica il comando
     originale, che per determinismo dà lo stesso documento.
   - Al massimo 500 passi; i più vecchi escono.
   - Un nuovo comando dopo un Annulla cancella i passi da ripetere.
   - **Anteprima di un gesto** (trascinamento, maniglie, cursori):
     `preview` applica senza registrare e sostituisce l'anteprima precedente;
     `commit` registra un solo passo con l'effetto totale; `cancel` ripristina
     il documento di prima del gesto.
   - `is_saved_at` / `mark_saved`: l'app sa se ci sono modifiche non salvate.
8. **Punti**: `StitchCache`.
   - Chiave: impronta FNV-1a a 64 bit dei bit dei `f64` della forma e dei
     parametri, più il tipo di punto.
   - Valore: `Result<Arc<[StitchPoint]>, StitchError>`. Un oggetto che non si
     può cucire tiene l'errore; l'app lo mostra.
   - Dopo un comando si rigenerano solo gli oggetti con un'impronta nuova.
9. **Esportazione**: `Document::to_machine(&mut StitchCache) ->
   MachineOutput { design, spans, skipped }`.
   - Concatena i punti degli oggetti nell'ordine del documento.
   - `ColorChange` fra due oggetti, salvo che abbiano entrambi un filo e lo
     stesso filo. Prima di un blocco con `color_change_at` il record va lì:
     un file aperto ed esportato torna uguale.
   - Fra due oggetti dello stesso filo: `Trim` prima del salto se il salto è
     più lungo di `settings.trim_jump_mm` (2,0 mm; da verificare con S1).
   - Nessun record `End`: come nei disegni letti, lo aggiunge lo scrittore.
   - Fili: uno per blocco colore; nessuno se nessun oggetto ne ha uno,
     altrimenti `FALLBACK_PALETTE` per i blocchi senza.
   - Unità: i `StitchPoint` (0,1 mm interi, y in giù) diventano `Record`
     `f64` senza altri arrotondamenti. I punti dei blocchi tornano record
     (`x · 10`, `−y · 10`) senza arrotondare: li quantizza lo scrittore, come
     quando il file è stato letto.
   - Il telaio va nel disegno solo se è dichiarato (`HoopSize::declared`).
   - `spans`: per ogni oggetto l'intervallo dei suoi record. `skipped`: gli
     oggetti senza punti, con l'errore.
10. **Importazione**: `Document::from_machine(&MachineDesign, nome)`.
    - Un blocco di punti per ogni blocco colore, con il suo filo.
    - Telaio: quello del file se il disegno ci sta, altrimenti la regola della
      P4 (misura + 10 mm, a passi di 10, almeno 100), non dichiarato.
    - Un disegno che non sta nel suo telaio attorno all'origine si sposta con
      il centro all'origine, di un numero intero di decimi di millimetro. Gli
      altri restano dove sono: aperti ed esportati, danno gli stessi byte.
    - La conversione 0,1 mm, y in giù → mm, y in su avviene solo qui.
11. **Limiti** (input non fidato, ADR 0014): `MAX_OBJECTS` = 10 000,
    `MAX_NODES` = 200 000 nodi in tutto il documento, coordinate entro
    `ricuci_stitch::MAX_COORDINATE_MM`. Un comando che li supera fallisce.

## Conseguenze

- Annulla e Ripeti valgono per ogni modifica, anche quelle di un agente IA
  (ADR 0008).
- Il test di ogni comando è semplice: applica, annulla, confronta.
- Il modello non ha una trasformazione per oggetto: il riquadro di selezione
  è allineato agli assi e l'ingresso si calcola sulla forma trasformata.
  L'ingresso «nel riferimento dell'oggetto» (P2, «Resta aperto») richiede
  un'opzione del motore → P6, con le zone.
- Il formato nativo (ADR 0014) serializza questi tipi: cambiarli richiede una
  nuova versione del file.
- La regola dei tagli è una stima: S1 la verifica sui campioni.
- Nella P4 l'anteprima centrava ogni disegno ma l'esportazione teneva le
  coordinate del file. Ora un disegno fuori dal suo telaio si centra davvero:
  la macchina cuce ciò che l'editor mostra. L'esportazione di quei file non
  è più uguale al byte a `cargo xtask convert`.

## Alternative scartate

- **Trasformazione per oggetto (posizione, rotazione, scala) sopra nodi
  locali**: il riquadro ruoterebbe con l'oggetto, ma il motore quantizza
  dentro i generatori e non può cucire nel riferimento locale senza
  cambiare il suo contratto. Si riconsidera con le zone (P6).
- **Matrice affine generica nei comandi**: l'angolo del riempimento si
  ricaverebbe con `atan2`, che il motore non usa (ADR 0010).
- **Storia a istantanee del documento intero**: semplice, ma ogni passo
  copia tutto il documento (un PES importato può avere centinaia di migliaia
  di punti).
- **Primitive parametriche (rettangolo, ellisse) come tipi a sé**: più
  varianti in ogni comando, nel file e nella UI; i nodi bastano e lo
  strumento Nodi le modifica.
- **Id casuali (UUID)**: niente determinismo nei file e nei test.
