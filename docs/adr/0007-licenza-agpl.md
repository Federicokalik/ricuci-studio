# ADR 0007 — Licenza AGPL-3.0, Plus fuori dal repository

- **Stato**: Accettato (2026-12-13)
- **Data**: 2026-12-13

## Contesto

Ricuci Studio sarà freemium: le funzioni sono uguali per tutti e l'unico ricavo
è l'abbonamento Ricuci Plus (endpoint IA senza configurazione, contenuti
mensili). L'utente ha scelto AGPL-3 per il codice e Plus fuori dal repository
(2026-12-13). Il convertitore TS è MIT.

## Decisione

- Il codice di questo repository è **AGPL-3.0-or-later**. Testo in `LICENSE`.
  Ogni file sorgente porta l'intestazione SPDX.
- **Plus resta fuori**: l'endpoint IA, i prompt lato server, i crediti e i
  contenuti mensili vivono in un altro repository o servizio. L'app parla con
  Plus solo tramite un'interfaccia pubblica (ADR 0008).
- **Font** solo OFL (Instrument Sans, Instrument Serif, IBM Plex Mono e quelli
  del lettering), con la licenza accanto ai file.
- **Dipendenze** solo con licenze compatibili con AGPL-3.0, controllate da
  `cargo-deny` nel gate.
- Il codice portato dal convertitore TS (MIT, stesso autore) passa sotto AGPL.
- Prima di accettare contributi esterni serve un accordo di licenza dei
  contributori (CLA o DCO), da decidere con un ADR prima che il repository
  diventi pubblico.
- Il repository resta locale e privato finché l'utente non decide di
  pubblicarlo. Il push è dell'utente.

## Conseguenze

- Chi distribuisce o offre in rete una versione modificata deve pubblicarne il
  codice: Ricuci resta aperto anche come servizio web.
- Plus può restare chiuso perché è un servizio separato.
- Alcune librerie (licenze proprietarie o non compatibili) non si possono usare.

## Alternative scartate

- **MIT come il convertitore**: chiunque può fare un servizio chiuso sopra
  Ricuci Studio.
- **Licenza proprietaria**: perde la fiducia e i contributi della comunità del
  convertitore.
- **Plus nello stesso repository**: renderebbe AGPL anche il servizio a
  pagamento.
