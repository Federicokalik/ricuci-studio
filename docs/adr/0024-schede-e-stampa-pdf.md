# ADR 0024 — Schede e stampa 1:1 in PDF

- **Stato**: Accettato (2026-12-22, inizio della P8)
- **Data**: 2026-12-22

## Contesto

La P8 porta la scheda di lavoro A4 e la stampa di posizionamento 1:1
(`docs/ROADMAP.md`, P8). La DoD chiede che la stampa 1:1 misuri giusto su
carta: l'utente stampa e misura nel run live (decisione del 2026-12-22), un
test controlla i numeri del file. Mockup
`docs/ui/mockup/{Produzione,Stampa}.dc.html`.

- egui non stampa. Un PDF si stampa ovunque: sul desktop col visualizzatore
  di sistema, nel browser col suo visualizzatore.
- `ricuci-text` legge i font con `skrifa` 0.49; l'app include i suoi font OFL
  (Instrument Sans, Instrument Serif, IBM Plex Mono).
- Candidate verificate il 2026-12-22 (Context7, `cargo tree`):
  - `krilla` 0.8.2: alto livello, ma porta `skrifa` 0.42, `read-fonts` 0.39,
    `write-fonts` e `subsetter`: una seconda pila di font nel bundle web;
  - `pdf-writer` 0.15 (MIT o Apache-2.0): scrittore a basso livello, con
    `bitflags`, `itoa`, `memchr` (già nel lock) e `ryu`.

## Decisione

1. **Crate nuovo `ricuci-print`** (core: niente UI, niente I/O, compila per
   wasm). Contiene il modello della pagina in millimetri (A4, Letter;
   origine in alto a sinistra, y verso il basso), le composizioni (scheda di
   lavoro, stampa di posizionamento) e la serializzazione PDF. Entra in `CORE`
   dei confini (`xtask/src/boundaries.rs`); dipende da `ricuci-doc`.
2. **PDF con `pdf-writer` 0.15**. I font si incorporano interi come
   CIDFontType2 con codifica Identity-H, larghezze e mappa ToUnicode, letti
   con `skrifa` (stessa versione del workspace). I flussi si comprimono con
   `miniz_oxide` 0.9 (già nel lock), a livello fisso. I font arrivano dal
   chiamante (`SheetFonts`): il core non legge file.
3. **Determinismo**. Nessuna data, nessun produttore variabile; `/ID` da
   un'impronta del contenuto. Stessa scheda, stessi byte.
4. **Scala esatta**. 1 mm = 72 / 25,4 pt. `/ViewerPreferences
   << /PrintScaling /None >>`. Segmento di controllo di 50 mm e la scritta
   «Stampa al 100 %». Un contenuto più grande del foglio va su più fogli, con
   un sormonto di 10 mm, segni per unirli e il numero del foglio.
5. **Scheda di lavoro A4**: intestazione, nome e file, miniatura dei punti
   nei colori dei fili, misure, punti, tempo stimato, macchina, telaio,
   tessuto, stabilizzatore, ago, spolina; tabella dei fili (numero, nome,
   codice, punti, metri); note per chi ricama. Per un disegno diviso, una
   sezione per parte con lo spostamento del telaio (ADR 0022).
6. **Stampa di posizionamento**: disegno 1:1 a colori o solo contorni; assi
   del centro; area del telaio; segmento di controllo; scritte e verso
   (ALTO); sequenza dei colori. Una o quattro sagome per foglio; A4 o Letter;
   posizione sul capo (petto, taschino, schiena, manica, cappello, libera)
   con un consiglio scritto da noi.
7. **Stampa dall'app**. Desktop: il PDF va in una cartella temporanea e si
   apre col visualizzatore di sistema (`explorer`, `open`, `xdg-open`, avviati
   senza shell, col percorso come unico argomento). Browser: il PDF si apre in
   una nuova scheda. «Esporta PDF» salva il file col dialogo.

## Conseguenze

- Il test della DoD legge il PDF prodotto: misure della pagina, segmento di
  50 mm, telaio e disegno in scala, `/PrintScaling /None`, byte uguali fra
  due esecuzioni.
- I PDF pesano quanto i font incorporati interi (qualche centinaio di KB). Se
  serve, un sottoinsieme dei glifi più avanti.
- Testo semplice: una riga, una lingua, niente legature; i testi della scheda
  sono nostri, i nomi dei fili e le note dell'utente passano per gli stessi
  font (un glifo mancante diventa «?»).

## Alternative scartate

- **`krilla`**: comodo, ma una seconda pila di font nel bundle web.
- **Font standard del PDF (Helvetica) senza incorporarli**: niente accenti
  oltre WinAnsi, tipografia diversa dall'app, resa che dipende dal
  visualizzatore.
- **Stampa da SVG o HTML**: sul desktop non c'è un browser; la scala dipende
  dal programma che stampa.

## Emendamento (2026-12-23, review di sicurezza della P8)

Punto 7, «Stampa» sul desktop: il PDF non va in una cartella temporanea
condivisa. Va in `<cartella dati>/stampe/` (permessi 0700 su Unix, file 0600),
con un nome nuovo per ogni stampa (`<nome> <n>.pdf`, creato con `create_new`);
senza cartella dati, nella cartella temporanea dell'utente su Windows e macOS
e in `$XDG_RUNTIME_DIR` su Linux, altrimenti la stampa si rifiuta. Le stampe
più vecchie di un giorno si tolgono. Su Windows il visualizzatore è
`%SystemRoot%\explorer.exe`, con il percorso assoluto; virgole e punti e
virgola del nome diventano spazi.
