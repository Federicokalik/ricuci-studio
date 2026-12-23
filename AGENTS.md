# AGENTS.md — Ricuci Studio

Regole per ogni agente che lavora in questo repository: Claude Code, Codex,
OpenCode e altri.

Leggere prima `README.md`, poi `docs/ROADMAP.md` (fase corrente) e gli ADR in
`docs/adr/`. Gli ADR accettati sono vincolanti: per cambiare una decisione si
scrive un nuovo ADR che sostituisce il precedente.

## Regole per ogni agente

- **Sola lettura**: `spec/`, `samples/`, `docs/ui/mockup/`, `LICENSE`. Non
  modificarli. Solo il coordinatore aggiorna `spec/`, con dati che arrivano
  dalla stanza sporca (ADR 0002).
- **Niente segreti nel repository**: niente `.env`, chiavi, token, credenziali.
  gitleaks gira in CI.
- **Stack**: Rust (edition 2024), workspace cargo. UI con egui/eframe e renderer
  wgpu. Web con `wasm32-unknown-unknown` e trunk (ADR 0003).
- **Architettura**:
  - i crate core `ricuci-geom`, `ricuci-stitch`, `ricuci-formats` e
    `ricuci-doc` non dipendono dalla UI e non fanno I/O di piattaforma
    (ADR 0004);
  - `ricuci-geom` e `ricuci-stitch` usano solo `std` (ADR 0004);
  - ogni crate core compila per `wasm32-unknown-unknown` (ADR 0004);
  - solo `ricuci-app` dipende da egui (ADR 0003);
  - l'oggetto vettoriale con i suoi parametri è la fonte di verità; i punti si
    derivano (ADR 0006).
- **Contratti** condivisi in `crates/ricuci-doc/` e nell'API `pub` di
  `crates/*/src/lib.rs`. Solo il coordinatore li cambia.
- **Date** in UTC nei metadati e nei file. Il fuso locale serve solo alla
  presentazione.
- **Lingua**: testi per l'utente in italiano, sempre tramite chiavi i18n.
  Codice, identificatori e commenti in inglese. Documentazione in italiano.
- **Regole di dominio**:
  - **Stanza pulita (ADR 0002).** Non leggere la cartella `re/` della stanza sporca, i binari di
    PE-DESIGN o output di decompilatori. Non copiare nomi, testi, icone o
    contenuti di Brother o di altri programmi (font, disegni, motivi). Le
    informazioni sul comportamento arrivano solo da `spec/`.
  - **Punti deterministici (ADR 0006).** Stesso input, stessi punti, al bit.
    Niente casualità senza seme, niente dipendenza dal tempo.
  - **Unità (ADR 0006).** Nel modello: millimetri `f64`, y verso l'alto. Nei
    formati macchina: interi da 0,1 mm, y verso il basso. La conversione avviene
    in un solo punto, all'uscita.
  - **Rete solo su scelta dell'utente (ADR 0008).** Nessuna chiamata di rete
    senza un'azione esplicita. Le chiavi API dell'utente non finiscono mai nei
    log, nei file dei disegni o nei messaggi di errore.
  - **Plus fuori dal repository (ADR 0007).** L'endpoint IA di Plus e i contenuti
    mensili non entrano qui.
- **Prima di dichiarare finito**: `cargo xtask gate` deve passare (esiste dalla
  P1).
- **Commit** convenzionali (`feat`, `fix`, `docs`, `refactor`, `test`, `chore`),
  con ambito facoltativo (`feat(stitch): …`). Staging per percorsi espliciti,
  **mai `git add -A`**. Niente `git stash` senza nome. **Mai push.**
- **Autore dei commit**: solo l'utente. Nessuna riga `Co-Authored-By` (né di
  Claude né di altri agenti) nei messaggi di commit, anche se lo strumento la
  propone (decisione dell'utente del 2026-12-23).

## Rust

Valgono per ogni agente. Claude Code ha anche le skill del plugin
`rust-skills` (`.claude/settings.json`).

- Edition 2024. `cargo fmt` e `cargo clippy -- -D warnings` puliti.
- Niente `unwrap()` o `expect()` fuori dai test. Errori come `enum` per crate;
  `thiserror` ammesso fuori da `ricuci-geom` e `ricuci-stitch`.
- Niente `unsafe` senza un commento `// SAFETY:` che spiega l'invariante.
- Niente `panic!` nelle librerie per input dell'utente: si restituisce un errore.
- Una dipendenza nuova serve un motivo nel commit e passa `cargo-deny`
  (licenze compatibili con AGPL-3.0).
- Test accanto al codice (`#[cfg(test)]`); test sui campioni in
  `crates/*/tests/`.

## Se sei un worker

La divisione del lavoro è in `docs/ORCHESTRAZIONE.md`. Il coordinatore è Claude
Code.

- Segui la spec del task. Per una domanda al coordinatore usa
  `orca orchestration ask`. Poi fermati e aspetta la risposta.
- Modifica **solo** i percorsi che la spec ti assegna. Per cambiare un contratto
  o un file di un altro worker, chiedi al coordinatore.
- Usa la porta di `trunk serve` indicata nella spec.
- Non avviare a mano da una tool call un server che resta in ascolto. Usa i
  comandi di `xtask` o chiedi.
- Committa **solo sul tuo branch**. **Mai merge su `main`, mai push.**
- Alla fine riporta: file toccati, comandi eseguiti con esito, che cosa resta
  aperto.
