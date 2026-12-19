# ADR 0015 — Interfaccia dell'editor

- **Stato**: Accettato (2026-12-19, con il piano della P5)
- **Data**: 2026-12-19

## Contesto

La P5 porta l'editor: strumenti, selezione, attributi, Semplice ed Esperto,
pannelli agganciati e flottanti (`docs/ROADMAP.md`, P5). Il mockup
(`docs/ui/mockup/Main.dc.html`) dà struttura, testi e scorciatoie.

- `docs/01-ARCHITETTURA.md` prevedeva `egui_dock` per la P5. Il mockup però
  non ha schede trascinabili: ha due layout, agganciato e flottante.
- egui non sfoca lo sfondo dietro un pannello. La ricerca del 2026-12-14
  (`docs/02-UI.md`) consiglia un modulo nostro con una texture fuori schermo.
- Le icone del mockup sono tracciati SVG nostri, a tratto, su griglia 24.
- Decisioni dell'utente del 2026-12-19:
  - icone nostre dal mockup;
  - vetro sfocato già nella P5, con ripiego traslucido;
  - in Semplice solo la Qualità (il Tessuto aspetta dati verificati);
  - in più: palette comandi Ctrl+K, strumento Misura, Trama con player.
- Preferenza dell'utente: interazioni fluide e resa realistica.

## Decisione

1. **Pannelli senza `egui_dock`**, con i due layout del mockup.
   - Agganciato: intestazione in alto, strumenti a sinistra, Proprietà a
     destra, Trama e barra di stato in basso; il telaio fra i pannelli.
   - Flottante: telaio a tutta finestra; gli stessi pannelli come schede
     arrotondate in vetro, staccate dai bordi.
   - L'interruttore è nell'intestazione e nella palette comandi.
2. **Vetro dei pannelli flottanti**.
   - Il canvas (fondo, telaio, griglia, punti) si disegna anche in una
     texture a metà risoluzione, con due passate di sfocatura.
   - Ogni pannello flottante legge la texture per coordinate di schermo e la
     tinge con il token `glass`.
   - Senza GPU (test) o se la texture non si crea: pannello traslucido.
3. **Icone**: i tracciati del mockup in una tabella Rust (`src/icons/`),
   disegnati con `epaint`.
   - Comandi dei tracciati: M, L, H, V, C, A, Z, assoluti e relativi.
   - Tratto da 1,6 punti su griglia 24, nel colore del testo.
   - Le icone che il mockup non ha si disegnano nello stesso stile.
4. **Semplice ed Esperto**: lo stesso file; cambia solo l'interfaccia.

   | | Semplice | Esperto |
   |---|---|---|
   | Strumenti | Seleziona, Sposta, Linea, Colonna, Riempi, Forme, con il nome | in più Nodi e Misura; solo icone |
   | Proprietà | nome, posizione e misura, filo, tipo di punto, larghezza della colonna, Qualità | in più densità, angolo, passo, passate, rinforzo, compensazione, mezzo punto, tipo di nodo |
   | Schede | Proprietà | Proprietà, Sequenza |

   - **Qualità** Leggera, Standard, Fitta, valori nostri:
     - satin e riempimento: densità × 0,85, × 1, × 1,15 del profilo 0;
     - filza: passo 2,5, 2,0, 1,6 mm.
   - In Esperto la densità è libera; se non corrisponde a una qualità, la
     Qualità mostra «Personalizzata».
5. **Forme**: Rettangolo, Ellisse, Poligono convesso (da 3 a 12 lati).
   - Si trascina per la misura; Maiusc dà quadrato o cerchio; Alt disegna dal
     centro; un clic mette la misura predefinita.
   - Cuore e Stella sono concavi: arrivano con il riempimento concavo (P6).
6. **Fili**: una palette nostra di 12 colori con nomi italiani, più «Altro
   colore…». Niente codici di marca: la libreria dei fili è in P9.
7. **Trama** (barra in basso):
   - un blocco per oggetto, largo quanto i suoi punti, nel colore del filo;
   - player, colore precedente e successivo, ricerca con un clic;
   - i punti dopo la testina si vedono attenuati: un uniform con l'indice
     dell'istanza, nello stesso shader;
   - tempo stimato a 700 punti al minuto (valore nostro).
8. **Palette comandi** (Ctrl+K): un registro dei comandi dell'app con
   etichetta tradotta, scorciatoia e, se il comando è spento, il motivo.
9. **Fluidità**:
   - trascinamenti, maniglie e cursori aggiornano i punti a ogni frame,
     rigenerando solo gli oggetti toccati (anteprima della storia, ADR 0013);
   - «Adatta» e lo zoom restano animati come nella P4;
   - le animazioni seguono `animation_time` di egui.
10. **Vista Contorni** sugli oggetti: il contorno vettoriale vero, nel colore
    del filo. Sui blocchi di punti resta il percorso dei punti (ADR 0012).

## Conseguenze

- Nessuna dipendenza nuova per pannelli e icone; `docs/01-ARCHITETTURA.md`
  toglie `egui_dock`.
- Il vetro sfoca solo il canvas, non gli altri pannelli; con la GPU spenta
  resta il colore `glass`.
- La misura degli fps della P4 si ripete con il vetro attivo.
- Schede trascinabili e layout liberi restano possibili più avanti, con un
  nuovo ADR, se gli utenti li chiedono.

## Alternative scartate

- **`egui_dock`**: schede trascinabili che il mockup non chiede, una
  dipendenza in più e uno stile da adattare ai nostri token.
- **Set di icone esterno** (Phosphor, Lucide): stile diverso dal mockup e
  dipendenze in più (font di icone o caricatore SVG).
- **Vetro senza sfocatura**: più semplice, ma lontano dal mockup; resta come
  ripiego.
- **Tessuto in Semplice con valori stimati**: parametri del motore senza
  dati verificati.
