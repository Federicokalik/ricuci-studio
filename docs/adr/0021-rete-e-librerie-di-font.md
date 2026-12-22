# ADR 0021 — Rete e librerie di font

- **Stato**: Accettato (2026-12-22, inizio della P7)
- **Data**: 2026-12-22

## Contesto

L'utente ha chiesto (2026-12-22) di poter cercare e scaricare font da
librerie gratuite e aperte, non solo Google Fonts, accettando condizioni e
privacy di ciascuna; e di aggiungere font dal proprio computer. È la prima
funzione di rete dell'app.

- ADR 0008: rete solo su scelta dell'utente, niente telemetria.
- ADR 0004: solo `ricuci-app` fa I/O di piattaforma.
- ADR 0009: dipendenze fissate, licenze controllate da `cargo deny`.
- Verificato il 2026-12-22: `api.fontsource.org` e `cdn.jsdelivr.net`
  rispondono con CORS aperto e servono TTF con la versione nell'URL;
  `raw.githubusercontent.com` serve i file di `google/fonts` a un commit
  fissato, con CORS aperto.

## Decisione

1. **Rete solo su clic**: elenco e download partono da un'azione
   dell'utente; niente chiamate all'avvio, niente telemetria, niente dati del
   disegno inviati.
2. **Librerie come dati** (`ricuci_text::catalog::SOURCES`): nome, host
   ammessi, pagine di condizioni e privacy. Nella P7:
   - **Google Fonts**: elenco incluso nell'app (`cargo xtask fonts-catalog`,
     dal repository `google/fonts` al commit
     `ba5b6e57f9ba58c967fbe54dafb5eaa12fcc77c9`, solo famiglie OFL con il
     sottoinsieme latino, il peso regolare); file da
     `raw.githubusercontent.com` allo stesso commit, controllati con lo SHA-1
     del blob git;
   - **Fontsource**: Google Fonts e altri font aperti; elenco da
     `api.fontsource.org` su richiesta; file TTF da `cdn.jsdelivr.net` con la
     versione npm nell'URL; nessuna impronta pubblicata, solo il tetto di
     dimensione.
   - Una libreria nuova si aggiunge come voce di `SOURCES`, con le stesse
     regole.
3. **Consenso per libreria**: al primo uso una finestra dice da quali host si
   scarica, che cosa ricevono (indirizzo IP e richiesta, nessun dato del
   disegno), e collega condizioni e privacy; si usa solo dopo «Accetto». La
   scelta resta nelle impostazioni dell'app e si revoca dalla stessa
   finestra.
4. **Licenze ammesse**: OFL-1.1, Apache-2.0, UFL-1.0, MIT, CC0-1.0,
   Unlicense. Gli altri font non si mostrano; ogni font mostra la sua licenza.
5. **Sicurezza**:
   - solo HTTPS, solo gli host della libreria; **nessun reindirizzamento**:
     ogni risposta 3xx è un errore (cambiato il 2026-12-22 dopo la review di
     sicurezza della P7: prima si controllava solo l'URL finale, ma l'host
     estraneo veniva comunque contattato); solo GET, niente cookie,
     User-Agent generico, nessun `Referer` nel browser;
   - l'indirizzo di un file viene sempre dall'elenco della libreria, mai da
     un file: Google Fonts si ricostruisce dalla chiave al commit fissato,
     Fontsource deve avere la forma esatta
     `/fontsource/fonts/{chiave}@{versione}/{sottoinsieme}-{peso}-{stile}.ttf`
     (`catalog::library_file`);
   - una scadenza di 30 s dall'inizio all'ultimo byte; tetto di 10 MiB, controllato mentre i dati arrivano
     (download interrotto oltre il tetto), 16 MiB per l'elenco;
   - impronta controllata prima di leggere il font, quando la libreria la
     dà; poi i limiti dell'ADR 0019.
6. **Cache per impronta SHA-256**: sul desktop una cartella dati dell'app,
   un file per font chiamato con l'impronta; sul web IndexedDB. Se manca,
   solo la memoria della sessione. All'apertura di un `.ric` l'app registra
   nella `FontLibrary` i font che ha in cache; gli altri restano mancanti,
   con «Scarica di nuovo» se vengono da una libreria.
7. **Font dal computer**: dialogo dei file (desktop e web), stessa cache e
   stessi controlli; la licenza è responsabilità dell'utente, la pagina lo
   dice.
8. **Client HTTP nostro** (cambiato il 2026-12-22: `ehttp` 0.8 segue i
   reindirizzamenti e non si possono spegnere): sul desktop `ureq` 3.6
   (MIT/Apache-2.0) con `max_redirects(0)`, solo HTTPS e una scadenza
   globale, TLS con `rustls` e il provider `ring` (niente C oltre a quello
   che Rust già richiede; `rustls` 0.23.49 lo segna come deprecato solo per
   l'assenza dello scambio di chiavi post-quantistico, accettabile per file
   di font pubblici: si rivede quando `aws-lc-rs` non chiederà CMake e un
   assembler su Windows); sul web `fetch` di `web-sys` con
   `redirect: "error"`, `referrerPolicy: "no-referrer"`, un
   `AbortController` per la scadenza e il corpo letto a blocchi.
   Sul desktop il client usa il proxy delle variabili d'ambiente
   (`HTTPS_PROXY`, `ALL_PROXY`), se l'utente l'ha impostato: è una sua
   scelta di rete, come nel browser.
   Hash con `sha1` e `sha2` (MIT/Apache-2.0). Licenza nuova ammessa solo per
   `webpki-roots` (CDLA-Permissive-2.0, l'elenco dei certificati radice di
   Mozilla), come eccezione in `deny.toml`.

## Conseguenze

- È il primo client di rete: servirà anche ai provider IA della P10, con le
  stesse regole (host fissi, consenso, niente dati non necessari).
- Un `.ric` con font scaricati si riapre senza rete solo sulla macchina che
  ha il font in cache; altrove il testo resta senza punti finché l'utente non
  lo scarica.
- Se Fontsource cambia un file senza cambiare versione, l'impronta del `.ric`
  non torna: il font è rifiutato, il testo resta senza punti, con il motivo.
- I worker non hanno rete: i test usano dati finti; la rete vera la prova il
  coordinatore nel run live.

## Alternative scartate

- **Solo Google Fonts**: l'utente vuole più librerie.
- **API di Google Fonts con chiave**: una chiave per l'utente o nel codice;
  i file sono WOFF2, che `skrifa` non legge.
- **Elenco online anche per Google Fonts**: l'API di GitHub ha un limite
  di richieste senza autenticazione; l'elenco incluso funziona anche senza
  rete.
- **`reqwest`**: più dipendenze (tokio) per un uso che chiede solo GET.
- **TLS con `aws-lc-rs`** (default di `ehttp`): richiede CMake e un
  assemblatore su Windows.
