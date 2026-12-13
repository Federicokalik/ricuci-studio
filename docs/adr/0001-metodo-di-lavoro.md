# ADR 0001 — Metodo di lavoro: ADR, roadmap a fasi, orchestrazione per livelli

- **Stato**: Accettato (2026-12-13)
- **Data**: 2026-12-13

## Contesto

Il progetto si sviluppa con più agenti AI e con sessioni che non condividono la
memoria. Senza un metodo comune ci sono tre rischi:

- le decisioni si perdono fra una sessione e l'altra e si ridiscutono;
- il lavoro parallelo collide sugli stessi file;
- una consegna si dichiara finita senza una verifica.

## Decisione

- Le decisioni che costerebbe cambiare dopo si scrivono come ADR in `docs/adr/`.
  Un ADR accettato è vincolante per ogni agente.
- Il lavoro segue `docs/ROADMAP.md`: fasi con obiettivo, deliverable spuntabili e
  una DoD misurabile. Una fase è chiusa solo con la DoD verificata.
- Ogni fase parte da un piano approvato dall'utente, salvato in `docs/plans/`.
- Il lavoro si assegna per difficoltà su tre livelli (`docs/ORCHESTRAZIONE.md`).
  Claude Code coordina e tiene contratti, aree sensibili, review, integrazione,
  run live e merge.
- I contratti si committano prima di ogni ondata parallela. I worker lavorano su
  file disgiunti, in worktree separati.
- A fine fase: merge `--no-ff` su `main`. Il push è dell'utente.

## Conseguenze

- Lo stato del progetto si ricostruisce dal repository: roadmap, piani, ADR, git
  log. Una sessione nuova riparte da «Cosa dobbiamo fare?».
- Ogni fase costa un piano e una chiusura scritta. È il prezzo della
  verificabilità.
- Le regole valgono per ogni agente perché stanno in `AGENTS.md`, letto da tutti.

## Alternative scartate

- **Solo issue tracker**: le decisioni restano sparse nei commenti e gli agenti
  non le leggono prima di lavorare.
- **Un solo agente, senza fasi**: niente parallelismo, contesto saturo sui
  compiti lunghi, nessun punto di verifica.
- **Documentazione fuori dal repository**: si disallinea dal codice e gli agenti
  non la vedono.
