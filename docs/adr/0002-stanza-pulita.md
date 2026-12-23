# ADR 0002 — Il repository è la stanza pulita

- **Stato**: Accettato (2026-12-13)
- **Data**: 2026-12-13

## Contesto

Ricuci Studio studia PE-DESIGN 11 per capire che cosa deve fare un programma di
ricamo. Il codice di Ricuci deve restare suo, anche sul piano legale (Direttiva
UE 2009/24/CE, L. 633/1941 art. 64-ter e 64-quater). Lo studio avviene in
una cartella locale fuori da questo repository, la stanza sporca, che contiene
note di analisi, dati grezzi ed evidenze REA (`re/`, `investigation.cany/`). Il
protocollo è nel README di quella cartella.

## Decisione

- Questo repository è la **stanza pulita**. Contiene solo spec comportamentali in
  parole nostre (`spec/`), campioni creati da noi (`samples/`) e il nostro codice.
- La **stanza sporca** resta fuori: la sua cartella `re/`, le evidenze REA, gli
  output di decompilatori e i binari di PE-DESIGN non entrano mai qui, né per
  copia né per citazione.
- Chi implementa legge solo `spec/`, `samples/` e i documenti di questo
  repository. Non apre la stanza sporca né i binari.
- Solo il coordinatore porta informazioni dalla stanza sporca in `spec/`, come
  descrizione di **che cosa** succede: layout di byte, parametri, invarianti,
  misure. Mai codice decompilato o tradotto.
- Ogni affermazione di una spec cita la sua classe di evidenza: `file-sample`,
  `black-box test`, `public doc`, `interop-decompile`. La decompilazione è
  ammessa solo per l'interoperabilità con i file (serializzazione PES v11).
- Gli algoritmi di punti vengono da analisi dei risultati e da letteratura
  pubblica, mai da corpi di funzione decompilati.
- Niente contenuti di Brother: font, disegni di libreria, motivi, riempimenti
  programmabili, testi e icone dell'interfaccia.
- Dalla P1 un controllo di `xtask` fallisce se compaiono percorsi o marcatori
  della stanza sporca.

## Conseguenze

- Il codice si può difendere: la sua storia mostra che nasce da spec scritte da
  noi.
- Le spec vanno scritte prima del codice e con cura. Una spec povera rallenta
  l'implementazione.
- I worker esterni (Codex, OpenCode) ricevono solo spec e campioni.
- Servono nuovi campioni per i casi non coperti (traccia S1 della roadmap).

## Alternative scartate

- **Un repository unico con `re/` dentro**: mescola le stanze e rende la
  separazione indimostrabile.
- **Implementare guardando l'output del decompilatore**: rischio legale e codice
  non nostro.
- **Nessuno studio del programma**: si perde la conoscenza del dominio che rende
  Ricuci utile e compatibile.
