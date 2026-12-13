# ADR 0005 — Formati in Rust, con il convertitore TS come oracolo

- **Stato**: Accettato (2026-12-13)
- **Data**: 2026-12-13

## Contesto

Il convertitore Ricuci (github.com/Federicokalik/embroidery-converter-kit,
v0.4.0, TypeScript, MIT) legge 13 formati e ne scrive 10, ZHS compreso. Studio è
in Rust, desktop e web (ADR 0003). Il fix del reader PES v11 fatto il 2026-11-02
sul branch `studio` non è mai stato pushato ed è perso; la sua spec è in
`spec/formats/`.

## Decisione

- I formati si portano in Rust nel crate `ricuci-formats`: 13 letture, 10
  scritture.
- Il convertitore TS v0.4.0 è l'**oracolo**: una sua build fissata genera i golden
  (punti, colori, byte) su un corpus di file pubblici e campioni nostri.
- I test confrontano:
  - lettura: stessi punti e stessi colori del TS;
  - scrittura: byte identici, oppure punti identici alla rilettura quando il TS
    stesso non è deterministico sui byte.
- Il lettore PES v11 si rifà dalla spec (`spec/formats/pes-v11-objects.md`,
  `pes-objects-primitives.md`), non dal codice perso.
- L'autore del codice TS è lo stesso: il port sotto AGPL è ammesso (ADR 0007).
- Il sito ricuci.app continua a usare il convertitore TS finché Studio non ha la
  parità. Poi si decide con un nuovo ADR.

## Conseguenze

- Un solo motore di formati per web e desktop.
- I bug noti del TS si ritrovano nei golden: un bug del TS corretto in Rust si
  documenta come eccezione nel test.
- I file privati del convertitore (fixtures non pubblicabili) non entrano nel
  repository.

## Alternative scartate

- **Tenere il core TS e chiamarlo dalla UI**: due linguaggi e un ponte JS, anche
  sul desktop.
- **Riscrivere da zero senza oracolo**: nessuna prova di parità con ciò che gli
  utenti usano già.
- **Usare una libreria esterna di formati**: licenze e copertura (ZHS, VIP, PES
  v11) non adatte.
