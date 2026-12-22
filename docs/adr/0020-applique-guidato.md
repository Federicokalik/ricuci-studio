# ADR 0020 — Appliqué guidato

- **Stato**: Accettato (2026-12-22, inizio della P7)
- **Data**: 2026-12-22

## Contesto

La P7 porta l'appliqué guidato: soste della macchina e bordo satin, festone o
zigzag (`docs/ROADMAP.md`, P7). Il mockup `docs/ui/mockup/Applique.dc.html`
mostra due metodi (rifilo sul telaio, forma già tagliata), tre bordi, la
larghezza del bordo, le soste automatiche, l'esportazione della forma di
taglio e i passaggi uno per uno.

- `BlockKind::Stop` e `machine::Command::Stop` esistono dalla P3; l'encoder
  dei formati scrive la sosta.
- Il campione pubblico `46-applique.pes` ha, nell'ordine, linea di posa
  (filza 2 mm), imbastitura (filza 2 mm, 0,5 mm più dentro) e copertura
  zigzag 3 mm, con soste fra i passaggi.
- Un contorno con buchi (una lettera) deve cucire anche i buchi.

## Decisione

1. **Un tipo di punto di una forma chiusa**: `StitchSpec::Applique`. I
   contorni Cut sono ammessi come sul riempimento; i fori legati no. Non sta
   nel menu dei tipi di punto: lo imposta la pagina dell'appliqué.
2. **Parametri** (`ricuci_stitch::AppliqueParams`): metodo (rifilo sul
   telaio, forma già tagliata), bordo (satin, festone, zigzag), larghezza del
   bordo (3,0 mm), densità (4,5), soste automatiche (accese).
3. **Passaggi** (`ricuci_stitch::applique`), su ogni anello (prima l'esterno,
   poi i buchi in ordine), ognuno dal punto dove è finito il precedente,
   senza salti, un filo solo:
   - rifilo sul telaio: posa (filza 2 mm) → sosta → imbastitura (filza, due
     giri) → sosta → bordo;
   - forma già tagliata: posa → sosta → imbastitura (zigzag leggero, 1,5 mm)
     → bordo;
   - bordo satin: satin centrato sul contorno, con rinforzo; zigzag: lo
     stesso satin con un quarto della densità, senza rinforzo; festone
     (`ricuci_stitch::blanket`): filza sul contorno con un dente verso
     l'interno ogni 2,5 mm.
   - Nel motore la sosta è `Kind::Stop`, un tipo di record nuovo.
4. **Soste**: con le soste automatiche accese, un `Kind::Stop` diventa
   `Command::Stop`; spente, un cambio colore verso lo stesso filo («cambio
   colore fittizio», mockup), per le macchine che si fermano solo al cambio
   colore.
5. **Forma di taglio**: `ricuci_doc::applique::cut_svg`, un SVG in
   millimetri con gli anelli dell'oggetto (y verso il basso, tre decimali,
   senza riempimento, tratto sottile), per un plotter da taglio. Funzione
   pura nel core; l'app la salva con il dialogo dei file.
6. **Copertura**: l'area della forma più metà del bordo; un appliqué sopra un
   riempimento lo buca come ogni altra copertura (ADR 0017).

## Conseguenze

- Il test della DoD controlla l'ordine delle soste per i due metodi, con le
  soste accese e spente, anche dopo PES riletto.
- I formati che non distinguono sosta e cambio colore (DST) la scrivono come
  cambio colore: l'ordine resta.
- Un filo solo per i tre passaggi: posa e imbastitura nel colore del bordo.
  Fili diversi per passaggio, se servono, in una fase successiva.

## Alternative scartate

- **Appliqué come oggetto a sé**: un corpo nuovo da trattare in ogni punto
  del modello (scelta col puntatore, trasformazioni, `.ric`, coperture); una
  forma chiusa con un tipo di punto riusa tutto.
- **Passaggi come oggetti separati inseriti dalla pagina**: modificare la
  forma dopo l'inserimento romperebbe l'allineamento dei tre passaggi.
- **Soste sempre come cambio colore**: la Trama mostrerebbe colori finti
  anche sulle macchine che hanno la sosta vera.
