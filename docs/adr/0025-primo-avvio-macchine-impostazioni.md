# ADR 0025 — Primo avvio, modelli di macchina, impostazioni e Home

- **Stato**: Accettato (2026-12-23, inizio della P9)
- **Data**: 2026-12-23

## Contesto

La P9 deve accogliere chi apre Ricuci Studio per la prima volta: la DoD chiede
che il primo avvio porti al telaio della propria macchina in meno di un minuto
(`docs/ROADMAP.md`, P9). Mockup `docs/ui/mockup/{PrimoAvvio,Home,Impostazioni}.dc.html`.

- Oggi l'app parte sull'editor vuoto e non ricorda niente: modalità Semplice o
  Esperto, tema e pannelli esistono ma non si salvano (`ricuci-app/src/actions.rs`,
  `app.rs`); eframe è senza `persistence`.
- I telai noti sono 21, di 6 marche (`ricuci-formats/src/hoops.rs`); le marche
  hanno un preset (`machines.rs`, ADR 0023).
- Il convertitore dell'utente (MIT) elenca 109 modelli di 12 marche con i loro
  telai (`apps/web/src/converter/machines-data.ts`). Lo script che li genera li
  ricava da tre report scritti da IA, riconciliati a mano: non da manuali o
  schede dei produttori. La raccolta ha qualche mese.
- Decisioni dell'utente del 2026-12-23: rifare ora un controllo incrociato dei
  modelli; impostazioni solo in mm e in italiano (lingue e pollici nella P11);
  Piano e IA e server MCP nella P10; aggiornamenti al primo pacchetto di
  rilascio.

## Decisione

1. **Modelli di macchina come dati verificati.** I modelli stanno in
   `data/machines/models.csv`: marca, modello, formato letto dalla macchina
   (fra quelli che scriviamo), telai (campo di ricamo in mm e nome), stato,
   fonti (URL), data del controllo. `cargo xtask machines` genera
   `crates/ricuci-formats/src/machine_models.rs` (`MACHINE_MODELS`); un test
   controlla che il file generato corrisponda ai dati.
2. **Controllo incrociato.** Per ogni modello si cercano almeno due fonti
   indipendenti, prima la pagina, la scheda o il manuale del produttore, poi
   rivenditori che riportano la scheda. Forum e pagine scritte da IA non
   contano. In disaccordo vince il produttore. Stato: «confermato» (fonte del
   produttore o due fonti concordi), «una fonte», «da verificare» (nessuna
   fonte: restano i telai del convertitore). Si aggiungono i modelli attuali
   delle stesse marche che mancano, con la stessa regola. Il resoconto va in
   `docs/ricerca/macchine-2026-12.md`. Mai fonti della stanza sporca
   (ADR 0002).
3. **Il campo di ricamo, non il telaio.** Le misure dei modelli sono il campo
   utile in cui la macchina cuce, come in `hoops.rs`.
4. **Primo avvio** in quattro passi, come il mockup: la macchina (marca, poi
   ricerca del modello, poi il telaio più grande), il livello (Semplice o
   Esperto), l'aspetto (tema, pannelli, colore di accento), la cartella dei
   ricami (sul desktop la Libreria la legge in background; nel browser
   «Importa file»). Ogni passo si salta. Alla fine la macchina entra in «Le mie
   macchine» (ADR 0023), il telaio va nel documento nuovo e si apre l'editor.
   Il primo avvio compare una volta sola; si riapre dalle Impostazioni.
   Un modello «da verificare» lo dice nella scheda, e i suoi telai si
   correggono da «Le mie macchine».
5. **Impostazioni.** Generale: livello, tema, pannelli, accento, salvataggio
   automatico (ADR 0028). Editor: le opzioni che l'editor ha già. Scorciatoie:
   l'elenco. Rimandi a «Le mie macchine» e alla Libreria. Unità solo mm, lingua
   solo italiano. Si salvano in `settings.json` nella cartella dati (desktop) o
   in `localStorage` (`ricuci.settings`, browser). Il file si legge come dato
   non fidato, con un tetto di dimensione; valori fuori dominio tornano al
   default; campi sconosciuti si conservano al salvataggio.
6. **Home.** L'app parte sulla Home (dopo il primo avvio): azioni «Disegna da
   zero», «Testo e monogrammi», «Disegno grande» (divisione su più telai),
   «Apri un file»; disegni recenti (desktop: file aperti di recente, nella
   Libreria; browser: copie della Libreria); «Le tue macchine»; ricerca fra i
   disegni. Le schede IA («Da foto o logo», «Descrivi e crea») arrivano con la
   P10. «Il mese di Ricuci» è un contenuto di Plus e resta fuori dal
   repository (ADR 0007). Aprire o creare un disegno porta all'editor.

## Conseguenze

- Il primo avvio non dipende dalla qualità dei dati: un modello non
  confermato si sceglie lo stesso, con l'avviso e i telai modificabili.
- I dati dei modelli si aggiornano rifacendo il controllo e rigenerando il
  file; il convertitore dell'utente può riprendere la stessa tabella.
- Le impostazioni diventano un archivio come macchine e coda: stesse regole
  di lettura (ADR 0023).
- Nella P10 le Impostazioni ricevono Piano e IA e il server MCP; nella P11
  lingue e pollici.

## Alternative scartate

- **Usare i 109 modelli così come sono**: dati non verificati, alcuni
  probabilmente sbagliati; l'utente ha chiesto un nuovo controllo.
- **Solo marca e catalogo dei telai**: dati sicuri, ma il primo avvio non
  saprebbe il telaio del proprio modello.
- **Persistenza di eframe** (`persistence`): salva lo stato della finestra in
  un formato suo, non leggibile come dato e non condiviso col browser nello
  stesso modo; l'archivio esplicito segue le regole già in uso.
