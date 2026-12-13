# 00 — Visione

## Il problema

Chi ricama a macchina oggi sceglie fra due mondi. I programmi semplici, come
PE-DESIGN, sono accessibili ma frenano chi cresce. I programmi professionali,
come Wilcom, sono potenti ma costosi e difficili. Lo studio di 10 compiti reali
su PE-DESIGN 11 (`docs/ricerca/flussi-pe-design.md`) mostra sei problemi che
tornano:

- le impostazioni valgono per l'oggetto successivo, non per quello selezionato;
- i comandi sono spenti senza dire perché;
- una sola idea diventa molti elementi da gestire;
- non c'è un controllo prima di cucire;
- l'utente deve sapere da solo telai, fermate dell'appliqué, rimontaggi;
- il programma chiede installazioni con riavvio mentre si lavora.

Ricuci oggi è un convertitore universale (ricuci.app): 13 formati letti e 10
scritti, nel browser, sul desktop e da riga di comando. Non sa ancora creare né
modificare un ricamo.

## Obiettivi

1. **Un motore di punti nostro**: filza, colonna satin e riempimento entro le
   tolleranze di `spec/DIRETTIVE-MOTORE.md` §8 su tutti i campioni (P2).
2. **Tutte le marche, in Rust**: 13 formati letti e 10 scritti con gli stessi
   risultati del convertitore TS v0.4.0 (P3).
3. **Veloce ovunque**: 50.000 punti a ≥ 60 fps sul desktop e ≥ 30 fps nel
   browser, dallo stesso codice (P4).
4. **Disegnare da zero**: linea, colonna, riempimento e forme sul telaio vuoto,
   con Annulla, in modalità Semplice ed Esperto (P5).
5. **Controllo cucitura sul disegno**: densità, satin troppo lunghi, salti senza
   taglio, fori e unione, con correzione in un clic (P6).
6. **Dal disegno alla macchina**: lettering, appliqué guidato, più telai, invio
   su USB o cartella (P7–P8).
7. **IA uguale per tutti**: consigli sui parametri, «Descrivi e crea», da foto a
   ricamo, con Plus, chiave propria, modello locale o MCP (P10).

## Non-obiettivi

- **Copiare PE-DESIGN o Wilcom.** Sono ispirazione. Flussi, nomi, testi e
  contenuti sono di Ricuci (ADR 0002).
- **Contenuti Brother.** Niente font, disegni di libreria, motivi o riempimenti
  di Brother. Ricuci ha i suoi.
- **Punti identici a PE-DESIGN.** Contano le proprietà misurabili, non il punto
  per punto (`spec/DIRETTIVE-MOTORE.md` §1).
- **Plus in questo repository.** L'endpoint IA e i contenuti mensili vivono
  altrove (ADR 0007).
- **Cloud obbligatorio.** Niente account per usare l'app, niente dongle. La rete
  serve solo quando l'utente la sceglie (ADR 0008).
- **Invio Wi-Fi alle macchine** finché il protocollo non è verificato. USB e
  cartella sono il percorso sicuro.

## Persone

| Persona | Chi è | Che cosa vuole |
|---|---|---|
| Chi inizia | Ha una macchina domestica a un ago e qualche ricamo scaricato | Scrivere un nome, ridimensionare un disegno, sapere che verrà bene prima di cucire |
| Hobbista esperto | Digitalizza da sé, usa più telai e appliqué | Controllo su densità, rinforzi, ordine di cucitura, senza cambiare programma |
| Laboratorio | Produce capi per clienti, spesso con macchine di marche diverse | Conversione in blocco, coda di produzione, scheda di lavoro, preventivi |
| Chi crea contenuti | Vende file o capi ricamati | Disegni puliti, licenza chiara, formati per tutte le marche |

## Principi

- **Un'idea, un oggetto.** I dettagli tecnici stanno dentro l'oggetto, non
  diventano elementi separati (ADR 0006).
- **Ciò che scegli vale per ciò che hai selezionato**, e l'app lo dice.
- **Un comando spento spiega perché** e come attivarlo.
- **Il controllo è continuo**, con semafori sul disegno, non un errore alla fine.
- **Stanza pulita**: comportamenti da spec in parole nostre, mai da codice altrui
  (ADR 0002).
- **Tutto in locale per default**: l'IA usa un server solo se l'utente lo sceglie
  (ADR 0008).
- **Deterministico**: stesso disegno, stessi punti, su ogni piattaforma
  (ADR 0006).

## Misure di successo

| Misura | Obiettivo | Come si misura |
|---|---|---|
| Fedeltà del motore | 15 casi su 15 entro tolleranza | Test sui campioni `samples/pe11/` (P2) |
| Parità dei formati | 13 letture e 10 scritture uguali al TS | Test sui golden (P3) |
| Fluidità | ≥ 60 fps nativo, ≥ 30 fps web, 50.000 punti | Contatore di frame (P4) |
| Primo ricamo da zero | Un rettangolo con riempimento esportato in PES e DST in meno di 1 minuto | Run live (P5) |
| Errori prima di cucire | Ogni caso del controllo cucitura ha un test | Suite del controllo (P6) |
