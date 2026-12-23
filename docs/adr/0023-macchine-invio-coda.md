# ADR 0023 — Macchine, compatibilità, simulazione, invio e coda

- **Stato**: Accettato (2026-12-22, inizio della P8)
- **Data**: 2026-12-22

## Contesto

La P8 porta il disegno sulla macchina e in laboratorio (`docs/ROADMAP.md`,
P8): invio su USB o cartella con controllo di compatibilità per marca,
simulazione su tessuti diversi, coda di produzione. Mockup
`docs/ui/mockup/{Invia,Produzione,Coda}.dc.html`; studio dei flussi §10
(«Prova generale»). La visione esclude il Wi-Fi finché il protocollo non è
verificato (`docs/00-VISIONE.md`).

- Gli scrittori dei formati segnalano ciò che il formato non sa tenere
  (`WarningCode`) e rifiutano ciò che non sa scrivere (`WriteError`)
  (`crates/ricuci-formats/src/lib.rs`).
- Il catalogo dei telai ha 6 marche (`crates/ricuci-formats/src/hoops.rs`).
  Il convertitore (stesso autore, MIT) ha preset per 8 marche e 109 modelli;
  i modelli arrivano con il primo avvio della P9 (decisione dell'utente del
  2026-12-22).
- L'app ha già una cartella dati e un archivio nel browser per i font
  (ADR 0021).

## Decisione

1. **Preset per marca** (`ricuci_formats::machines`), dalla lista del
   convertitore: Brother (PES; anche PEC e DST), Janome (JEF; anche DST),
   Husqvarna Viking (VIP; anche VP3 e HUS), Pfaff (VP3; anche VIP), Singer
   (XXX), Tajima (DST), Melco (EXP), Zeng Hsing (ZHS). Ogni preset ha i telai
   della sua marca in `hoops.rs`, se ce ne sono.
2. **Le mie macchine**. L'utente salva le sue macchine: nome, preset, formato
   scelto, telai posseduti (dal catalogo o personalizzati), velocità in punti
   al minuto (700 di default), destinazione preferita. Sul desktop un file JSON
   nella cartella dati; nel browser `localStorage`. Il file si legge come dato
   non fidato: limiti di dimensione e di campi, mai un panic.
3. **Compatibilità**. Ricuci non inventa limiti di macchina che non conosce.
   I controlli sono:
   - entra nel telaio scelto, anche ruotato;
   - scrittura di prova nel formato: un errore blocca, un avviso si mostra;
   - colori nel file: DST non li tiene, la sequenza va sulla scheda;
   - le regole del controllo cucitura (ADR 0017).
   Le azioni proposte sono «Riduci al N %» (scala dell'intero disegno, un
   passo di Annulla) e «Dividi su più telai» (ADR 0022).
4. **Stime** (`ricuci_doc::stats`, valori nostri, presentati come stima):
   - conteggi di punti, cambi colore, tagli e soste;
   - tempo = punti ÷ velocità + 10 s per cambio colore, 4 s per taglio,
     15 s per sosta;
   - filo superiore = somma delle lunghezze dei punti × 1,25 + 2 mm per
     punto; spolina = somma delle lunghezze × 0,4;
   - preventivo = pezzi × tempo per pezzo × costo orario.
5. **Simulazione sui tessuti**. Tessuti procedurali nostri nello shader, senza
   foto, in scala in millimetri: cotone, lino, denim, felpa, feltro, spugna.
   Si vedono nella vista Realistica dell'editor e nella pagina Simula. Il
   tessuto non cambia i parametri dei punti (resta a S1).
6. **Dati di produzione** del documento: tessuto, stabilizzatore, ago,
   spolina e note. Sono campi facoltativi del `.ric`; la versione resta 1
   (ADR 0014: i campi sconosciuti si ignorano).
7. **Invio**.
   - Desktop: chiavetta rilevata da sola (nome, spazio libero) oppure una
     cartella. Rilevamento con `sysinfo` (MIT, sola feature `disk`), solo
     nativo.
   - Browser: download. Più file uno alla volta, con «Scarica tutti» in
     sequenza; niente ZIP.
   - Wi-Fi: escluso. Il comando spento lo dice.
   - Scrittura: nome sicuro; mai sovrascrivere senza conferma; scrittura
     atomica con `sync_all`; rilettura e confronto dei byte; poi «puoi
     togliere la chiavetta». Il telaio della macchina va allo scrittore
     (`WriteOptions::hoop`).
   - Area sensibile: le decisioni sono del coordinatore; l'implementazione va
     a un worker Claude, con una review indipendente.
8. **Coda di produzione**. Ordini (cliente, consegna, colore) e lavori
   (disegno, pezzi, pezzi fatti, macchina, note). Un lavoro tiene una **copia
   congelata** del disegno (il `.ric`) con il suo riepilogo: si invia o si
   sposta su un'altra macchina anche se il file originale cambia o sparisce.
   Sul desktop una cartella nella cartella dati; nel browser IndexedDB.
   Corsie per macchina con l'ora di fine stimata e un tempo fisso fra due
   lavori (10 minuti, valore nostro); «Raggruppa per colore» ordina i lavori
   di una corsia per ridurre i cambi di filo. Le scorte dei fili arrivano con
   la libreria della P9.

## Conseguenze

- Il test della DoD scrive, per ogni preset, il file in una cartella
  temporanea e lo rilegge: estensione, formato riconosciuto, byte e punti.
- Le stime e i valori fissi si correggono senza cambiare il formato: sono
  parametri.
- Una dipendenza nuova (`sysinfo`), da approvare con `cargo deny`.
- Linux e macOS: rilevamento coperto da test con dati finti; la prova dal
  vivo arriva con la prima build su quei sistemi.

## Alternative scartate

- **Limiti per macchina (punto massimo, colori massimi) dal mockup**: valori
  non verificati; un limite sbagliato blocca un file buono o lascia passare
  un file cattivo. Si usano solo i limiti del formato, che lo scrittore
  conosce.
- **Lavoro in coda come riferimento al file**: si rompe se il file si sposta
  e non funziona nel browser.
- **Cartella scelta a mano per la chiavetta**: più semplice, ma l'utente deve
  sapere quale disco è la chiavetta (decisione dell'utente: rilevamento).
- **Wi-Fi**: protocolli non verificati (visione).

## Emendamento (2026-12-23, review di sicurezza della P8)

- **Verifica dell'invio «al meglio»**: dopo la rinomina il file finale si
  rende persistente con `sync_all` su ogni sistema; la rilettura può venire
  dalla cache del sistema, quindi scopre gli errori di scrittura dell'app e
  del file system, non una chiavetta che mente. Nessun messaggio promette di
  più.
- **Stampe**: i PDF da stampare vanno in una cartella dell'utente
  (`<cartella dati>/stampe/`), con un nome nuovo per ogni stampa; si tolgono
  dopo un giorno. Mai in una cartella temporanea condivisa.
- **Avanzi**: un file di 0 byte con lo stesso nome sulla destinazione è un
  avanzo di un invio interrotto e si sostituisce senza chiedere.
