# ADR 0027 — Conversione in blocco

- **Stato**: Accettato (2026-12-23, inizio della P9)
- **Data**: 2026-12-23

## Contesto

La P9 porta la conversione in blocco; la DoD chiede che 100 file convertiti
abbiano un rapporto per file (`docs/ROADMAP.md`, P9; mockup
`docs/ui/mockup/Converti.dc.html`).

- Oggi si converte un file alla volta, solo da riga di comando
  (`cargo xtask convert`). `ricuci-formats` ha `detect`, `read` e `write`; la
  P8 ha portato il controllo di compatibilità (`compat`), i nomi sicuri
  (`send/names.rs`) e la scrittura atomica (`files.rs`).
- Nel browser i download multipli si bloccano o chiedono un permesso per
  file (P8).

## Decisione

1. **Core puro, un file per volta.** `ricuci-formats::batch::convert(byte,
   nome, &[Target], &Options) -> FileReport`. Legge il file (formati macchina
   e `.ric`), applica le opzioni e scrive un file per destinazione. Niente
   I/O: il chiamante legge e scrive.
2. **Destinazioni**: macchine di «Le mie macchine» (formato e telai) oppure
   formati senza macchina (solo riscrittura, senza controllo del telaio).
3. **Opzioni**:
   - controllo prima di scrivere: telaio, numero di colori, punti troppo
     lunghi;
   - adatta al telaio: riduce fino all'80 %; oltre, il file è «da dividere»
     e non si scrive;
   - usa i fili che ho: sostituisce i colori con i più vicini del cassetto
     (ADR 0026);
   - salta i file già convertiti (stesso nome in uscita).
4. **Rapporto per file**: esito (Fatto, Con modifiche, Saltato in parte, Non
   leggibile, Da dividere), misure, punti, formato di partenza, file scritti e
   una nota (per esempio «ridotto al 92 % per 130 × 180»). Un errore su un file
   non ferma gli altri.
5. **Nomi** dal modello `{nome}_{macchina}.{formato}`, con le regole della P8
   (al massimo 200 byte, nomi riservati, nessun separatore di percorso);
   doppioni numerati; mai sovrascrivere senza conferma.
6. **Desktop**: file e cartelle (ricorsive, con limiti, senza seguire i
   collegamenti), cartella di uscita, `write_atomic`; rapporto a schermo e in
   CSV accanto ai file. **Browser**: un solo file ZIP con i file convertiti e
   il rapporto CSV, scritto da noi con `miniz_oxide` (già nel lock).
7. **Fuori dal thread**: ogni file è un job (ADR 0029); l'interfaccia mostra
   l'avanzamento e si può fermare.

## Conseguenze

- Lo stesso core serve la Libreria («Converti in altri formati») e, nella
  P10, lo strumento MCP di conversione.
- Il test della DoD usa 100 file generati e presi dai campioni, con esiti
  diversi, senza dischi veri.

## Alternative scartate

- **Un download per file nel browser**: 100 conferme del browser, o download
  bloccati.
- **Conversione nel thread dell'interfaccia a fette**: l'app resta lenta per
  minuti con molti file grandi.
- **Riscrivere sempre senza controllo**: è il comportamento del convertitore
  di oggi; con le macchine note si può fare meglio, e il controllo resta
  un'opzione.
