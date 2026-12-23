# AGENTS.md — Ricuci Studio

[English](AGENTS.md) · Traduzione italiana di `AGENTS.md`, che fa fede.

Regole per ogni agente che lavora in questo repository: Claude Code, Codex,
OpenCode e altri. Le stesse regole valgono per le persone che contribuiscono.
La seconda metà del file racconta come si costruisce il progetto: il metodo
che il maintainer e gli agenti usano dalla prima fase.

Leggere prima `README.it.md`, poi la roadmap (`ROADMAP.it.md`) e gli ADR in
`docs/adr/`. Gli ADR accettati sono vincolanti: per cambiare una decisione si
scrive un nuovo ADR che sostituisce il precedente.

## Regole per ogni agente

- **Sola lettura**: `LICENSE`. Nella copia di lavoro del maintainer anche
  `spec/`, `samples/` e `docs/ui/mockup/`. Queste cartelle sono private e non
  sono nel repository pubblico (ADR 0031). Solo il coordinatore aggiorna
  `spec/`.
- **Niente segreti nel repository**: niente `.env`, chiavi, token,
  credenziali. gitleaks controlla tutta la storia in CI.
- **Stack**: Rust (edition 2024), workspace cargo. UI con egui/eframe e
  renderer wgpu. Web con `wasm32-unknown-unknown` e trunk (ADR 0003).
- **Architettura**:
  - i crate core `ricuci-geom`, `ricuci-stitch`, `ricuci-formats` e
    `ricuci-doc` non dipendono dalla UI e non fanno I/O di piattaforma
    (ADR 0004);
  - `ricuci-geom` e `ricuci-stitch` usano solo `std` (ADR 0004);
  - ogni crate core compila per `wasm32-unknown-unknown` (ADR 0004);
  - solo `ricuci-app` dipende da egui (ADR 0003);
  - l'oggetto vettoriale con i suoi parametri è la fonte di verità; i punti si
    derivano (ADR 0006).
- **Contratti** in `crates/ricuci-doc/` e nell'API `pub` di
  `crates/*/src/lib.rs`. Solo il coordinatore li cambia.
- **Date** in UTC nei metadati e nei file. Il fuso locale serve solo alla
  presentazione.
- **Lingue**:
  - testi per l'utente in italiano, sempre tramite chiavi i18n (le altre
    lingue arrivano con la fase P11);
  - codice, identificatori e commenti in inglese;
  - documentazione pubblica in inglese con la traduzione italiana; i documenti
    di `docs/` e gli ADR sono in italiano, con le traduzioni inglesi in
    `docs/en/` e un indice inglese degli ADR.
- **Regole di dominio**:
  - **Stanza pulita (ADR 0002).** Mai leggere né usare codice decompilato, i
    binari di PE-DESIGN o di altri programmi proprietari, o l'output di
    decompilatori. Mai copiare nomi, testi, icone o contenuti (font, disegni,
    motivi) di Brother o di altri programmi. Il comportamento si conosce solo
    dalle spec comportamentali del progetto, scritte in parole nostre, e dalla
    documentazione pubblica.
  - **Punti deterministici (ADR 0006).** Stesso input, stessi punti, al bit.
    Niente casualità senza seme, niente dipendenza dal tempo.
  - **Unità (ADR 0006).** Nel modello: millimetri `f64`, y verso l'alto. Nei
    formati macchina: interi da 0,1 mm, y verso il basso. La conversione
    avviene in un solo punto, all'uscita.
  - **Rete solo su scelta dell'utente (ADR 0008).** Nessuna chiamata di rete
    senza un'azione esplicita. Le chiavi API dell'utente non finiscono mai nei
    log, nei file dei disegni o nei messaggi di errore.
  - **Plus fuori dal repository (ADR 0007).** L'endpoint IA di Plus e i
    contenuti mensili non entrano qui.
- **Prima di dichiarare finito**: `cargo xtask gate` deve passare.
- **Commit** convenzionali (`feat`, `fix`, `docs`, `refactor`, `test`,
  `chore`), con ambito facoltativo (`feat(stitch): …`). I messaggi del
  progetto sono in italiano; chi contribuisce può scrivere in inglese.
  Staging per percorsi espliciti, **mai `git add -A`**. Niente `git stash`
  senza nome. **Gli agenti non fanno mai push.**
- **Autore dei commit**: solo l'autore umano. Nessuna riga `Co-Authored-By`,
  né di Claude né di altri agenti, anche se lo strumento la propone (decisione
  del maintainer del 2026-12-23).

## Rust

- Edition 2024. `cargo fmt` e `cargo clippy -- -D warnings` puliti.
- Niente `unwrap()` o `expect()` fuori dai test. Errori come un `enum` per
  crate; `thiserror` ammesso fuori da `ricuci-geom` e `ricuci-stitch`.
- Niente `unsafe` senza un commento `// SAFETY:` che spiega l'invariante.
- Niente `panic!` nelle librerie per input dell'utente: si restituisce un
  errore.
- Una dipendenza nuova serve un motivo nel commit e passa `cargo-deny`
  (licenze compatibili con AGPL-3.0).
- Test di unità accanto al codice (`#[cfg(test)]`); test su campioni e corpus
  in `crates/*/tests/`.

## Come lavoriamo

Ricuci Studio lo costruisce un maintainer con agenti di IA. Il metodo è
nell'ADR 0001 e non è cambiato dalla prima fase.

- **Fasi.** La roadmap è una sequenza di fasi (P0, P1, …). Ogni fase ha
  deliverable e una definizione di fatto che si prova con un test o con un
  run live. Una fase si apre con un piano scritto e si chiude con un merge su
  `main`.
- **Decisioni.** Una decisione che costerebbe cambiare dopo diventa un ADR
  prima del codice che ne dipende.
- **Tre livelli di lavoro**, assegnati per difficoltà, non per volume:
  1. i task semplici e ripetitivi, con uno schema già deciso, vanno a
     subagenti economici, e un controllo meccanico accetta il risultato;
  2. i task medi (pochi file, una decisione locale) li fa il coordinatore,
     Claude Code;
  3. le slice pesanti (un modulo con i suoi test, una sezione di UI) vanno a
     worker, ognuno nel proprio worktree e branch git: Codex sui crate core,
     OpenCode sull'app. Il coordinatore tiene contratti, stanza pulita,
     sicurezza, review, integrazione e merge.
- **Ondate.** In ogni fase:
  - ondata 0: il coordinatore scrive ADR, contratti e spec, con i test della
    definizione di fatto marcati `#[ignore]`;
  - ondata 1: i worker implementano in parallelo, su file disgiunti;
  - ondata 2: il coordinatore rivede ogni diff, fa i merge, corregge e fa
    girare il gate.
- **Review di sicurezza.** Un agente indipendente, in sola lettura, rivede ogni
  area sensibile (lettura dei file, rete, archivi locali, invio dei file alla
  macchina) prima che la fase si chiuda. Quello che trova si corregge nella
  stessa fase.
- **Run live.** Prima della chiusura il coordinatore usa l'app vera, nativa e
  nel browser, sui flussi nuovi, e corregge quello che una persona noterebbe.
- **Stanza pulita.** Il comportamento degli altri programmi si studia fuori da
  questo repository. Nella copia di lavoro del maintainer entrano solo spec
  comportamentali, in parole nostre e con la classe di evidenza (ADR 0002).
- **Pubblicazione.** Il repository pubblico si esporta dalla copia di lavoro
  del maintainer con una riscrittura deterministica: le cartelle private
  escono dalla storia, e la storia ha il maintainer come solo autore
  (ADR 0031).

## Se sei un worker

Il coordinatore è Claude Code. Il coordinatore dà a ogni worker la spec del
suo task.

- Segui la spec del task. Per una domanda al coordinatore usa
  `orca orchestration ask`. Poi fermati e aspetta la risposta.
- Modifica **solo** i percorsi che la spec ti assegna. Per cambiare un
  contratto o un file di un altro worker, chiedi al coordinatore.
- Usa la porta di `trunk serve` indicata nella spec.
- Non avviare a mano da una tool call un server che resta in ascolto. Usa i
  comandi di `xtask` o chiedi.
- Committa **solo sul tuo branch**. **Mai merge su `main`, mai push.**
- Alla fine riporta: file toccati, comandi eseguiti con esito, che cosa resta
  aperto.

## Se contribuisci da GitHub

Leggi [CONTRIBUTING.it.md](CONTRIBUTING.it.md). Le pull request sono
benvenute. Il maintainer porta le modifiche accettate nella copia di lavoro, e
tornano su GitHub con l'esportazione successiva, a tuo nome.
