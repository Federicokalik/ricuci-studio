# Contribuire

[English](CONTRIBUTING.md) · **Italiano**

Grazie dell'interesse per Ricuci Studio. Il progetto è un'alpha e lo
costruisce un maintainer con agenti di IA (vedi [AGENTS.it.md](AGENTS.it.md)),
quindi le modifiche entrano in un modo un po' diverso dagli altri progetti.

## Prima di iniziare

- Leggi [AGENTS.it.md](AGENTS.it.md): le regole valgono anche per le persone.
  Le più importanti sono la **stanza pulita** (mai usare codice decompilato o i
  contenuti di programmi di ricamo proprietari) e i **punti deterministici**.
- Per qualcosa di più grande di una piccola correzione, apri prima una issue e
  descrivi che cosa vuoi cambiare. Le decisioni che costerebbe cambiare dopo
  hanno bisogno di un ADR (`docs/adr/`), che il maintainer scrive o accetta.

## Segnalare un bug

Apri una issue con:

- che cosa hai fatto, che cosa ti aspettavi e che cosa è successo;
- la versione (`0.0.10-alpha`), il sistema (Windows, macOS, Linux o il
  browser) e, per il browser, nome e versione;
- un file di ricamo che mostra il problema, se puoi condividerlo. Non allegare
  file che non hai il diritto di condividere.

Problemi di sicurezza: vedi [SECURITY.it.md](SECURITY.it.md), non una issue
pubblica.

## Modificare il codice

1. Fai un fork del repository e crea un branch.
2. Compila e prova con `cargo xtask gate`. Servono Rust (fissato in
   `rust-toolchain.toml`), [trunk](https://trunkrs.dev), `cargo-deny` e
   `gitleaks`. Alcuni test leggono campioni privati che non sono in questo
   repository; senza di loro si saltano, con una nota.
3. Segui le regole Rust di [AGENTS.it.md](AGENTS.it.md): `cargo fmt`, `cargo
   clippy -- -D warnings`, niente `unwrap()` fuori dai test, errori invece dei
   panic, test accanto al codice.
4. I testi per l'utente passano dalle chiavi i18n di
   `crates/ricuci-app/locales/it.toml` (per ora in italiano). Codice e
   commenti in inglese.
5. Commit convenzionali (`feat`, `fix`, `docs`, `refactor`, `test`, `chore`),
   in inglese o in italiano.
6. Apri una pull request che dica che cosa cambia e come l'hai provata.

## Come entra una pull request

Il repository pubblico si esporta dalla copia di lavoro del maintainer
(ADR 0031). Quando una pull request è accettata, il maintainer la applica lì
con il tuo nome come autore, e torna qui con l'esportazione successiva. La pull
request si chiude con il link al commit.

## Licenza

Contribuendo accetti che il tuo contributo sia distribuito con la
[AGPL-3.0-or-later](LICENSE), come il resto del progetto.
