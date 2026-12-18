# ADR 0012 — Anteprima dei punti con wgpu e file nell'app

- **Stato**: Accettato (2026-12-18)
- **Data**: 2026-12-18
- **Aggiornato**: 2026-12-18, nella stessa fase, dopo il run live, due
  richieste dell'utente e la review di sicurezza: punti 2, 4, 5, 6 e 7.

## Contesto

La P4 deve aprire un ricamo, mostrarlo fluido sul desktop e nel browser e
salvarlo in un altro formato (`docs/ROADMAP.md`, P4). La DoD chiede, con
50.000 punti, almeno 60 fps nativi e 30 fps nel browser.

- L'ADR 0003 vuole i punti disegnati con un callback wgpu, non con widget.
  egui-wgpu 0.38 dà `CallbackTrait` con `prepare` e `paint` nello stesso render
  pass di egui.
- Nel browser wgpu usa WebGPU; la riserva è WebGL2, che non ha storage buffer
  né compute shader.
- I file macchina hanno record in 0,1 mm con y in giù; il modello dell'app usa
  mm con y in su (ADR 0006). La camera dell'app lavora già in mm del modello
  (`crates/ricuci-app/src/camera.rs`).
- I file macchina della P4 non hanno oggetti: solo punti, salti, tagli e cambi
  colore. Gli oggetti arrivano con la P5.
- L'app deve leggere file dell'utente sul desktop e nel browser, senza rete
  (ADR 0008).

## Decisione

1. **Mesh a istanze.**
   - La CPU costruisce un `SegmentInstance` per segmento: estremi `a` e `b` in
     mm `f32`, colore RGBA8, tipo. Sono 24 byte, little-endian, senza `unsafe`.
   - Il vertex shader espande ogni istanza in un rettangolo di 6 vertici
     (`vertex_index`), nello spazio dello schermo.
   - Il buffer delle istanze va sulla GPU solo quando cambia il disegno (un
     numero di generazione). A ogni frame cambia solo un uniform: camera,
     vista, pixel per punto.
   - Shader e pipeline usano solo funzioni di WebGL2: vertex buffer per istanza,
     uniform buffer, niente storage buffer, niente compute.
   - Prima del caricamento si controlla `max_buffer_size` del dispositivo.
2. **Unità.** La conversione dei record per l'anteprima sta in un solo punto,
   `crates/ricuci-app/src/mesh.rs`: `x / 10` e `−y / 10`, da 0,1 mm con y in giù
   a mm con y in su. La GPU riceve `f32`.
   - Il disegno si mostra **centrato nel telaio**: lo scostamento
     (`LoadedDesign::offset_mm`) è il centro del suo ingombro e muove solo
     l'anteprima. I byte salvati tengono le coordinate del file.
   - Prima l'origine dei record era il centro del telaio: un PES con l'origine
     in un angolo finiva in un telaio di 170 × 360 mm (run live).
3. **Segmenti.**
   - Punto: un record `Stitch` preceduto da un record `Stitch`.
   - Salto: un record `Jump`, dalla posizione precedente.
   - Dopo `Trim`, `ColorChange`, `Stop` ed `End` nessun segmento: il primo
     `Stitch` dopo di loro è solo un punto ago.
   - Colore: il filo del blocco. `ColorChange` passa al filo successivo, `Stop`
     no. Senza filo si usa una palette di riserva fissa.
   - Le istanze seguono l'ordine di cucitura: il punto dopo copre il punto
     prima.
4. **Viste**, con un solo shader e il modo nell'uniform:
   - **Realistica**: filo largo 0,40 mm, almeno 1 px; estremi arrotondati;
     ombreggiatura cilindrica sulla sezione e bordo più scuro; salti nascosti.
     Su richiesta dell'utente, durante la fase:
     - torsione dei capi come bande diagonali leggere, che spariscono quando
       il filo è troppo sottile sullo schermo;
     - il filo si stringe e si scurisce negli ultimi 0,3 mm, dove l'ago lo
       porta nel tessuto;
     - ombra morbida verso il basso a destra, disegnata prima del filo con i
       sei vertici che nella vista Punti servono ai pallini: cade sui punti
       precedenti e sul tessuto, mai sul proprio filo.
   - **Punti**: linea di 1 px nel colore del filo; punti ago come pallini se il
     segmento sullo schermo supera 4 px; salti tratteggiati.
   - **Contorni**: sui file macchina, il percorso dei punti come linea di 1 px
     nel colore del filo al 70 %, senza punti ago né salti (scelta dell'utente,
     2026-12-18). Dalla P5, sugli oggetti, mostra i loro contorni.
   - Antialias con l'alfa sul bordo. Tasti 1, 2 e 3.
5. **Telaio.**
   - Il telaio del file, se l'ingombro del disegno non lo supera.
   - Altrimenti, per asse: l'ingombro del disegno più 10 mm, arrotondato ai
     10 mm in su, minimo 100 mm.
   - La griglia disegna solo le linee visibili, al massimo 2000 per asse: il
     lavoro dipende dallo schermo, non dal telaio.
6. **File.**
   - Dialoghi con `rfd` (MIT): sul desktop `FileDialog` in un thread, con il
     risultato su un canale; nel browser `AsyncFileDialog` per aprire.
   - Nel browser il salvataggio è un **download diretto** dal clic sul formato
     (Blob, link con `download`). Il dialogo di `rfd` scriveva quando il clic
     aveva già perso l'attivazione dell'utente e mostrava un suo riquadro in
     inglese (run live). `js-sys` e `web-sys` entrano fra le dipendenze wasm,
     alle versioni che eframe già blocca.
   - Un dialogo alla volta.
   - Trascinamento dei file sul desktop e nel browser.
   - Formato dall'estensione, poi dalla firma (`ricuci_formats::detect`).
   - Un file oltre `ricuci_formats::MAX_INPUT_LEN` si rifiuta prima di
     leggerlo: sul desktop dal file aperto (solo file regolari), nel browser
     dalla dimensione del `File`.
   - Un disegno con più di `MAX_RECORDS` record o con un lato oltre 10 m non
     si apre (`OpenError::DesignTooLarge`).
   - Sul desktop il salvataggio scrive un file temporaneo e lo rinomina.
   - «Salva come…» offre i 10 formati scrivibili. La data JEF è l'ora UTC
     corrente, passata dall'app (ADR 0011, punto 5).
   - Avvisi ed errori dei formati si mostrano tradotti, dalle chiavi i18n dei
     loro codici.
   - Nessuna rete.
7. **Misura.**
   - Gli fps si misurano nell'app, dal tempo di `egui::InputState::time`
     (funziona anche in wasm), sugli ultimi 240 frame: fps medi, frame al 95°
     percentile, CPU per frame.
   - Modalità sviluppo (build debug, `--dev`, `?dev`): contatore visibile e
     ridisegno continuo.
   - Misura automatica (`--bench [file]`, `?bench`): disegno sintetico
     deterministico da 50.000 punti o il file dato, percorso di camera fisso,
     una riga `RICUCI_BENCH` per vista. Sul desktop senza vsync.
   - Un errore della GPU si registra nel log invece di chiudere l'app.

## Conseguenze

- Disegnare 50.000 punti costa una sola draw call per vista e nessun lavoro di
  CPU per frame: la fluidità dipende dalla GPU, non da egui.
- La stessa mesh serve desktop, WebGPU e WebGL2. Un effetto che richiede
  storage buffer o compute va deciso con un nuovo ADR.
- I test della mesh girano senza GPU. I test di interfaccia (kittest) non
  eseguono il callback: le viste si provano a occhio nel run live.
- La vista Contorni cambia significato con la P5: oggetti invece di percorsi.
- `rfd` entra fra le dipendenze di `ricuci-app` (ADR 0009). Su Linux usa il
  portale XDG e carica `libdbus` a runtime: nessuna libreria di sistema per la
  build.
- Le icone si scelgono con gli strumenti, in P5: la P4 usa testi.

## Alternative scartate

- **Disegno con `egui::Painter`** (una forma per punto): la tassellazione di
  egui gira sulla CPU a ogni frame; con 50.000 segmenti non regge i 30 fps nel
  browser.
- **Vertex buffer con i rettangoli già espansi sulla CPU**: sei vertici per
  segmento, quattro volte la memoria, e un nuovo caricamento a ogni cambio di
  spessore o di zoom.
- **Storage buffer letto nel vertex shader**: più semplice, ma WebGL2 non lo
  supporta e la riserva del browser si perderebbe.
- **Contorno dei blocchi colore** per la vista Contorni: più vicino al mockup,
  ma serve un inviluppo concavo che la P4 non ha. L'utente ha scelto il
  percorso sottile.
- **Dialoghi nativi scritti a mano** (Win32, portale XDG, `<input>` nel
  browser): tre implementazioni da mantenere; `rfd` le copre con una licenza
  MIT.
