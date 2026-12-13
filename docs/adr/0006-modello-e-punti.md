# ADR 0006 — L'oggetto è la fonte di verità; i punti sono derivati e deterministici

- **Stato**: Accettato (2026-12-13)
- **Data**: 2026-12-13

## Contesto

Lo studio dei flussi mostra un problema: una sola idea dell'utente diventa molti
elementi da gestire (`docs/ricerca/flussi-pe-design.md`). L'editor deve
rigenerare i punti quando cambia un parametro. `spec/DIRETTIVE-MOTORE.md` fissa
unità e quantizzazione.

## Decisione

- Il documento contiene **oggetti**: geometria vettoriale più parametri (tipo di
  punto, densità, angolo, rinforzi, compensazione, filo). Un'idea dell'utente è
  un oggetto.
- I **punti sono derivati**: si generano dagli oggetti e si tengono in cache.
  Esiste anche l'oggetto «blocco di punti» per i file importati senza oggetti.
- La generazione è **deterministica**: stesso input, stessi punti al bit, su ogni
  piattaforma. Niente casualità senza seme, niente tempo.
- **Unità**: nel modello millimetri `f64` con y verso l'alto. In uscita interi da
  0,1 mm con y verso il basso. La conversione avviene in un solo punto
  (quantizzazione in `ricuci-stitch`).
- Ogni modifica passa da un **comando** registrato per l'Annulla. Anche le
  modifiche fatte da un agente IA (ADR 0008).
- Il formato del file nativo si decide in P5 con un ADR nuovo.

## Conseguenze

- Cambiare un parametro aggiorna subito i punti dell'oggetto selezionato.
- Il determinismo rende possibili test con hash e confronti fra web e desktop.
- Serve una cache dei punti per oggetto, invalidata dai comandi.
- L'esportazione nei formati macchina perde gli oggetti: il file nativo è
  l'unico che li conserva.

## Alternative scartate

- **Punti come fonte di verità**: ogni modifica dei parametri diventa una
  ricostruzione manuale.
- **Unità intere fin dal modello**: errori di arrotondamento accumulati nelle
  trasformazioni.
- **Generazione non deterministica** (per esempio con parallelismo senza
  ordine): test fragili e file diversi fra web e desktop.
