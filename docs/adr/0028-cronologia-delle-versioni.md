# ADR 0028 — Cronologia delle versioni

- **Stato**: Accettato (2026-12-23, inizio della P9)
- **Data**: 2026-12-23

## Contesto

La P9 porta la cronologia delle versioni con il confronto; la DoD chiede che
la cronologia ripristini una versione precedente (test) (`docs/ROADMAP.md`,
P9; mockup `docs/ui/mockup/Cronologia.dc.html`). La P10 chiede che una
modifica via MCP crei prima una versione.

- Oggi c'è solo l'Annulla, in memoria (`ricuci-doc/src/history.rs`: 500 passi,
  256 MiB) e il salvataggio del `.ric` versione 1 (ADR 0014), che ignora i
  campi sconosciuti. Il documento non ha un identificatore.
- Il mockup prevede il salvataggio automatico ogni 2 minuti, versioni con nome,
  il confronto con la versione attuale e il ripristino.

## Decisione

1. **Una versione è un'istantanea intera** del documento in `.ric`, compressa
   con `miniz_oxide`, più i metadati: ora UTC, nome facoltativo, automatica o
   no, riassunto (oggetti, punti, colori). Si ripristina senza ricostruire
   passaggi intermedi.
2. **Identità del documento.** Il `.ric` riceve un campo facoltativo `id` (128
   bit casuali in esadecimale), creato con il documento nuovo o al primo
   salvataggio di un file che non lo ha. Versione del formato invariata: chi
   non lo conosce lo ignora. «Salva come copia» crea un id nuovo.
3. **Dove**: desktop `<dati>/versioni/<id>/`; browser IndexedDB. Mai accanto al
   file dell'utente.
4. **Quando**: a ogni salvataggio; ogni 2 minuti se il documento è cambiato
   (impostazione, attiva di default); con «Dai un nome a questa versione»;
   prima di ogni ripristino; dalla P10, prima di una modifica via MCP.
5. **Conservazione**: le versioni con nome restano; le automatiche restano
   tutte per 24 ore, poi una al giorno per 30 giorni, poi una alla settimana.
   Al massimo 200 versioni o 500 MB per documento: si tolgono prima le
   automatiche più vecchie. La regola è una funzione pura (`retain`) con test.
6. **Confronto**: `ricuci-doc::versions::diff(a, b) -> Vec<Change>` elenca
   oggetti aggiunti, tolti e cambiati (geometria, parametri, colore), cambi
   d'ordine e la differenza di punti, cambi colore e tagli. La pagina mostra
   l'elenco e una dissolvenza fra i due disegni.
7. **Ripristino**: crea prima una versione dello stato attuale, poi sostituisce
   il documento in un solo passo di Annulla. «Salva come copia» scrive la
   versione scelta in un file nuovo.
8. **Archivio non fidato**: indice e istantanee si leggono con tetti; una
   versione illeggibile si salta e si segnala, senza bloccare le altre.

## Conseguenze

- Lo spazio cresce con i documenti grandi; i tetti per documento lo limitano.
- Il salvataggio automatico funziona anche nel browser, dove non si scrive il
  file: la versione è lì l'unica copia di sicurezza.
- La P10 usa la stessa funzione per la versione prima di una modifica MCP.

## Alternative scartate

- **Salvare la storia dei comandi** e rigiocarla: fragile se il motore
  cambia, lenta su storie lunghe.
- **Versioni accanto al file** (`.ric` numerati o cartella nascosta): sporca le
  cartelle dell'utente e la Libreria.
- **Differenze testuali fra i JSON**: illeggibili per l'utente; il confronto
  va fatto sugli oggetti.
