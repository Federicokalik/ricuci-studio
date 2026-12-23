# ADR 0031 — Pubblicazione dal repository interno

- **Stato**: Accettato (2026-12-23, inizio della A1)
- **Data**: 2026-12-23

## Contesto

Ricuci Studio esce su GitHub come 0.0.9-alpha, in
`Federicokalik/ricuci-studio`. Le decisioni dell'utente del 2026-12-23 sono
nella roadmap interna, fase A1:

- storia pubblica riscritta, con l'utente come solo autore;
- nessuna riga «Co-Authored-By»;
- nessun documento interno dello studio in nessun commit;
- documentazione in inglese e italiano;
- Release con i binari e demo web.

Questo repository resta la fonte del lavoro. La sua storia (481 commit alla
chiusura della P9) ha tre problemi per il pubblico:

- 344 messaggi con «Co-Authored-By»;
- l'indirizzo email personale in ogni commit;
- cartelle interne: piani, ricerche, roadmap interna, campioni salvati con
  PE-DESIGN, spec della stanza pulita, configurazione degli agenti.

I piani citano gli hash dei commit, quindi questa storia non si riscrive.

## Decisione

1. **Il pubblico si ricava, non si scrive.** `cargo xtask export <cartella>`
   procede così:
   - clona `main` e i suoi tag in una cartella nuova
     (`git clone --no-local --single-branch`);
   - riscrive il clone con `git filter-repo` e le regole di questo ADR;
   - verifica il risultato.

   Il push dal clone verso GitHub lo fa l'utente. Il repository pubblico non è
   mai un remote di questo repository.
2. **Percorsi privati**, tolti da ogni commit:
   - `docs/plans/`, `docs/ricerca/`, `docs/ORCHESTRAZIONE.md`;
   - `docs/ROADMAP.md` (roadmap interna);
   - `docs/ui/` (mockup di design, comprese le pagine di Plus);
   - `.claude/`, `CLAUDE.md`, `.serena/`, `.task-spec.md` (configurazione e
     file di lavoro degli agenti);
   - `samples/` (file salvati con PE-DESIGN) e i golden decodificati da quei
     file (`crates/ricuci-formats/tests/golden/…/pe11*`): contengono i punti
     di font, motivi e riempimenti programmabili di PE-DESIGN (ADR 0002);
   - `spec/` (spec comportamentali della stanza pulita).
3. **Testo sostituito in ogni file di ogni commit**: i percorsi locali della
   stanza sporca diventano una descrizione («la cartella della stanza
   sporca»), il nome utente del computer diventa `<utente>`, il link al
   mockup privato sparisce. Le regole, le parole vietate e gli indirizzi da
   sostituire stanno in un file privato, `.claude/export.txt`: nessun file
   pubblico li contiene, nemmeno scritti a pezzi. Senza quel file il comando
   non parte. Il controllo della stanza pulita usa le stesse parole vietate
   sul codice.
4. **Messaggi e autori**:
   - dai messaggi si tolgono le righe che iniziano con `Co-Authored-By:` e
     `🤖 Generated with`;
   - autore e committente di ogni commit e di ogni tag diventano
     `Federico <52151944+Federicokalik@users.noreply.github.com>`.
5. **Verifiche obbligatorie**: l'esportazione fallisce se una di queste non
   passa sul clone.
   - Nessuna riga `Co-Authored-By` nei messaggi.
   - Nessun percorso privato nei file di nessun commit.
   - Nessun oggetto della storia (file, commit, tag) contiene il nome utente del
     computer, l'indirizzo email personale o il percorso locale della stanza
     sporca, senza distinguere maiuscole e minuscole. Il comando scrive queste
     parole a pezzi, così supera i suoi stessi controlli.
   - Un solo autore, con l'indirizzo noreply.
6. **Determinismo**: stesso repository interno, stesse regole, stessa versione
   di `git filter-repo` (`a40bce548d2c`), quindi stessi hash. Ogni
   esportazione successiva aggiunge commit in avanti e il push non ha bisogno
   di forza. Se esiste già un clone pubblico, il comando rifiuta l'esportazione
   quando il suo `HEAD` non è antenato del nuovo. Cambiare le regole cambia
   tutti gli hash, quindi serve un ADR nuovo.
7. **L'albero interno è pubblicabile.** Fuori dai percorsi privati, ogni file
   deve poter uscire così com'è.
   - `AGENTS.md` è pubblico: metodo di lavoro e regole per gli agenti.
   - Le regole solo interne stanno in `CLAUDE.md`: stanza sporca,
     orchestrazione, roadmap interna.
   - Nessun file pubblico cita percorsi locali.
8. **Lingue**:
   - i documenti di radice sono in inglese, con la traduzione italiana `.it.md`
     (README, AGENTS, CONTRIBUTING, ROADMAP, SECURITY);
   - `docs/` resta in italiano, con la traduzione inglese in `docs/en/`;
   - gli ADR restano in italiano, con un indice inglese.
   - L'interfaccia dell'app resta in italiano fino alla P11.
9. **Test con file privati**: se `samples/pe11` manca, i test che lo leggono si
   saltano con un messaggio su stderr. Nel repository interno la cartella c'è e
   i test girano sempre.
10. **Release e demo**:
    - al push di un tag `v*`, `.github/workflows/release.yml` costruisce i
      binari di Windows, Linux e macOS e il bundle web;
    - crea una prerelease con i binari e, in ogni archivio, `LICENSE`, `NOTICE`
      e le licenze dei font e dei dati;
    - `.github/workflows/pages.yml` pubblica il bundle web su GitHub Pages;
    - i binari non sono firmati.
11. **CI** su ubuntu, windows e macos, con gitleaks su tutta la storia.

## Conseguenze

- La storia interna e i suoi hash restano validi per piani e ADR.
- Pubblicare una fase nuova è ripetibile: chiusura della fase, export, push
  dell'utente.
- Un dato privato sfuggito in un commit vecchio si toglie solo con regole nuove,
  quindi con tutti gli hash nuovi e un force push. Le verifiche del punto 5
  servono a scoprirlo prima del primo push.
- Chi contribuisce dal pubblico non ha `samples/` né `spec/`: alcuni test si
  saltano e le spec comportamentali restano del coordinatore (ADR 0002).
- I contributi esterni entrano nel repository interno (patch o cherry-pick) e
  tornano al pubblico con l'esportazione successiva. La procedura si scrive
  quando arriva il primo contributo.

## Alternative scartate

- **Pubblicare questo repository con un force push dopo la riscrittura**: si
  perdono gli hash citati nei piani, e i documenti interni dovrebbero uscire
  dalla storia anche qui.
- **Un repository pubblico nuovo con un solo commit iniziale**: storia pulita ma
  senza la storia del progetto. L'utente ha scelto di riscriverla.
- **Due alberi divergenti, uno interno e uno pubblico, mantenuti a mano**: ogni
  modifica andrebbe portata due volte, e prima o poi qualcosa sfugge.
