# ADR 0018 — Budget di lavoro della geometria e determinismo con la cache

- **Stato**: Accettato (2026-12-19, durante la P6)
- **Data**: 2026-12-19

## Contesto

Con la P6 un file `.ric` porta forme concave, contorni in più e fori legati.
Il motore ne ricava aree con le booleane dell'ADR 0016, a ogni modifica, e il
controllo cucitura (ADR 0017) ne confronta le coperture.

Due giri di review di sicurezza indipendente hanno costruito file piccoli che
bloccavano l'app:

- **primo giro**: una sola booleana poteva costare minuti o gigabyte (passate
  di divisione che non convergevano, memoria quadratica su un vertice
  condiviso). Le correzioni hanno dato a ogni operazione un tetto di circa
  0,75 s e 210 MB;
- **secondo giro**: i chiamanti moltiplicavano quel tetto. Un riempimento con
  64 fori legati a stelle da 1001 nodi costava 128 s all'apertura; pettini
  incrociati 33–50 s a ogni aggiornamento del controllo.

Un tetto per oggetto non basta, e un tetto per aggiornamento rischia di
rompere l'ADR 0006 (stesso input, stessi punti): se un risultato in cache non
costa nulla, gli stessi punti dipenderebbero da che cosa la cache contiene.

## Decisione

1. **Budget condiviso** in `ricuci-geom`: `Work`, unità deterministiche
   (dipendono solo dalla geometria), che contano il lavoro e la memoria prima
   di allocarla. Ogni operazione ha una variante `*_within(…, &mut Work)`;
   oltre il budget `BooleanError::TooComplex`. Un'operazione da sola ha al
   massimo `Work::DEFAULT_UNITS`.
2. **Budget del documento** in `ricuci-doc`:
   - l'esportazione (`to_machine`) consuma `DOC_WORK_UNITS` in ordine di
     cucitura; un riempimento che non ci sta non ha punti
     (`StitchError::TooLarge`) e il controllo lo segnala;
   - il controllo ha il suo `CHECK_WORK_UNITS`; le coperture si calcolano solo
     per gli oggetti con riquadri che si toccano; quando il budget finisce, un
     problema informativo «Controllo incompleto» dice quali regole si sono
     fermate.
3. **Costo memorizzato**: ogni risultato tenuto in cache (copertura,
   copertura ristretta di un foro, intersezione o contatto fra due coperture)
   porta le unità che è costato, e chi lo riusa le carica sul proprio budget.
   Il conto è così una funzione del documento: stessi punti e stessi problemi
   a cache fredda o calda, qualunque sia la storia delle modifiche.
4. **Fori legati per riquadri**: un foro conta solo se il suo riquadro tocca
   quello del riempimento; uno lontano non entra nella chiave della cache né
   nell'area cucita.
5. **Correggi tutto** fa al massimo tre passate su un budget.
6. **Storia**: oltre ai 500 passi, un limite di 256 MB stimati; oltre, si
   perdono i passi più vecchi; l'ultimo resta sempre.

## Alternative considerate

- **Tempo come limite**: semplice, ma rompe il determinismo (ADR 0006) e
  cambia con la macchina. Scartato.
- **Controllo in un thread separato**: tiene fluida l'interfaccia anche su
  documenti pesanti, ma nel browser senza thread non basta e non limita la
  memoria. Da valutare più avanti insieme a questo ADR, non al suo posto.
- **Un tetto per oggetto senza budget del documento**: non limita i documenti
  con molti oggetti pesanti. Scartato.

## Conseguenze

- Un documento costruito apposta non blocca più l'app per più di circa 2 s
  all'apertura (misure nel piano della P6).
- Forme molto pesanti (per esempio stelle da 1000 nodi usate come fori)
  possono restare senza punti, con il motivo: è il prezzo del limite.
- Limite misurato alla chiusura della P6 (quarto giro della review): fino a
  circa 1000 riempimenti forati a vicenda dentro un telaio tutto è cucito
  (apertura 2,1 s); con 2000 riempimenti piccoli 625 restano senza punti e
  l'apertura sale a 3,15 s. Il controllo ne elenca al più 100. Si migliora
  con restringimenti più economici e un filtro sul foro ristretto (P9).
- Ogni calcolo distinto si carica una volta per esportazione o per
  controllo; la differenza con i fori si fa a passi; le voci della cache
  confrontano i loro ingressi (una collisione di chiave costa un ricalcolo,
  mai un risultato sbagliato).
- I valori delle costanti si tarano sulle misure in release; cambiarli cambia
  quali oggetti di un documento estremo restano senza punti, non i punti
  degli altri.
- Un'app futura che tolga un limite deve tenere il principio del costo
  memorizzato, o i punti torneranno a dipendere dalla cache.
