# ADR 0019 — Testo ricamabile

- **Stato**: Accettato (2026-12-22, inizio della P7)
- **Data**: 2026-12-22

## Contesto

La P7 porta il lettering: testo dritto e ad arco, monogrammi con cornice,
un'altezza minima per ogni carattere con un avviso (`docs/ROADMAP.md`, P7;
mockup `docs/ui/mockup/Lettering.dc.html`). Servono font, contorni delle
lettere, un'impaginazione e i punti delle lettere.

- I font di Brother non si possono usare (ADR 0002, `spec/00-feature-map.md`
  §5). L'ADR 0007 ammette solo font OFL nell'app.
- L'ADR 0009 aveva rimandato alla P7 il ripiego per i caratteri che i nostri
  font non hanno.
- egui legge già i font con `skrifa` 0.49 (MIT/Apache-2.0), nel `Cargo.lock`.
- I punti devono essere gli stessi su ogni piattaforma (ADR 0006, ADR 0010).
- Il campione pubblico `35-text-truetype.pes` (font TrueType convertito da
  PE-DESIGN) ha un satin con punti quasi orizzontali sulle aste oblique della
  «A»: una direzione per zona, non perpendicolare al tratto.

## Decisione

1. **Crate nuovo `ricuci-text`**, core (ADR 0004): niente UI, niente I/O,
   compila per `wasm32-unknown-unknown`. Dipende da `ricuci-geom`, `skrifa`,
   `sha1`, `sha2`, `serde_json`. `ricuci-doc` dipende da `ricuci-text`. Emenda
   l'elenco dei crate dell'ADR 0004 e `CORE` in `xtask/src/boundaries.rs`.
2. **Sei font inclusi**, file originali non modificati con il loro `OFL.txt`
   (`crates/ricuci-text/fonts/`): Bebas Neue, Pacifico, Instrument Serif,
   Playfair Display, Caveat, IBM Plex Mono. Instrument Serif e IBM Plex Mono
   hanno una sola copia, qui: l'app la usa anche per l'interfaccia.
3. **Font come dati non fidati**: al massimo 10 MiB, 20 000 punti per glifo,
   400 000 per impaginazione, 200 caratteri per testo. Un font che non si
   legge dà un errore, mai un panic. Contorni senza hinting, alla dimensione
   non scalata (unità font intere per TrueType, aritmetica a virgola fissa per
   CFF); poi la scala in millimetri con sole operazioni esatte; le quadratiche
   diventano cubiche; le rotazioni con `ricuci_geom::sin_cos_deg`.
4. **Altezza** = altezza delle maiuscole misurata: la cima del contorno
   del glifo «H» sopra la linea di base; senza «H», `sCapHeight` della
   tabella OS/2; senza nemmeno quella, 0,7 em. (Cambiato il 2026-12-22
   durante la W1: nei corsivi `sCapHeight` non corrisponde alle lettere,
   Caveat 610 unità contro una «H» di 700: un testo «di 20 mm» sarebbe
   stato alto 23 mm.)
5. **Impaginazione**:
   - spaziatura in millimetri dopo ogni lettera;
   - crenatura per coppie dalla tabella GPOS (formati 1 e 2) o `kern`; una
     tabella che non si legge dà nessuna crenatura, non un errore; niente
     legature, niente script complessi;
   - curvatura da −100 % a +100 %: arco di cerchio di angolo 360° × |c|; ogni
     lettera ruotata sulla tangente al centro del suo avanzamento, senza
     deformarla; positivo verso l'alto, negativo verso il basso (letto sempre
     da sinistra a destra); ±100 % è un cerchio intero;
   - monogramma: le prime tre lettere non vuote; quella centrale è 1,4 volte
     più alta; le laterali sulla stessa linea di base;
   - origine: il centro della linea di base (per il monogramma, della lettera
     centrale).
6. **Altezza minima per font**: valori nostri per i sei inclusi (Bebas Neue 6,
   Pacifico 10, Instrument Serif 8, Playfair Display 9, Caveat 12, IBM Plex
   Mono 5 mm); per gli altri font si calcola dal tratto più sottile, che deve
   restare di almeno 0,6 mm. Sotto il minimo c'è un avviso, nella pagina e
   nel controllo cucitura (regola «Testo troppo piccolo», correzione «porta al
   minimo»), non un rifiuto.
7. **Caratteri mancanti**: si saltano; la pagina e il controllo cucitura li
   elencano (regola «Lettere non disponibili»). Niente font di ripiego. Un IME
   per lingue CJK fa arrivare i caratteri, ma i nostri font non li hanno.
8. **Oggetto vivo** (ADR 0006): `ObjectBody::Text` con testo, riferimento al
   font, altezza, spaziatura, crenatura, disposizione, fissaggio fra le
   lettere, tipo di punto e posizione (origine e angolo).
   - Trasformazioni: spostamento, rotazione, scala proporzionale (cambia
     altezza e spaziatura). Scala libera e specchio sono rifiutati con un
     errore proprio.
   - «Converti in forme» fa del testo riempimenti con contorni, modificabili
     con Nodi.
   - Copertura = unione delle aree delle lettere (satin e riempito): i fori e
     le unioni automatiche dell'ADR 0017 valgono anche per il testo. Il
     contorno non copre.
9. **Punti delle lettere**:
   - Riempito: il riempimento a zone della P6 sull'area delle lettere.
   - Contorno: filza su ogni anello.
   - **Satin per zone** (`ricuci_stitch::satin_fill`): le zone della P6 a 0°;
     una zona più larga che alta si rifà a 90°; in ogni zona i punti vanno da
     un bordo all'altro, alternati; quelli oltre 7 mm si spezzano come il
     satin della P6; rinforzo lungo il centro della zona; compensazione del
     ritiro.
   - Le lettere si cuciono in ordine di scrittura; le lettere che si toccano
     (corsivi) si uniscono prima. Fra due lettere un salto, con fissaggio e
     taglio sopra la soglia del documento se il fissaggio è acceso.
10. **Font per riferimento nel `.ric`**, mai i byte: incluso (id stabile),
    di una libreria (fonte, chiave, famiglia, URL con versione, SHA-256),
    locale (famiglia, SHA-256). I font disponibili stanno nella
    `FontLibrary` della cache dei punti; un testo con un font mancante resta
    senza punti, con il motivo (regola «Carattere mancante»).

## Conseguenze

- L'app web cresce di circa 1,1 MB di font (più l'elenco di Google Fonts,
  ADR 0021).
- `Object::bounds` non conosce i contorni di un testo (servono i byte del
  font): limiti, scelta col puntatore e copertura del testo passano dalla
  cache dei punti.
- La qualità del satin automatico dipende dal disegno delle lettere: va
  provata a occhio nel run live su ogni font; per lettere grandi la pagina
  consiglia il riempito.
- Un'app della P6 non apre un `.ric` con testi o appliqué (variante
  sconosciuta): stesso formato principale, contenuti nuovi.

## Alternative scartate

- **Testo convertito in forme all'inserimento**: niente modifica successiva
  del testo; contro l'ADR 0006 (i parametri sono la fonte di verità).
- **Font digitalizzati a mano (colonne satin disegnate)**: qualità migliore,
  ma lavoro per ogni glifo di ogni font; impossibile per i font scaricati.
- **Satin perpendicolare al tratto (asse mediano)**: più vicino alla
  digitalizzazione a mano, ma un algoritmo di ricerca, fragile su curve e
  giunzioni; da valutare dopo il run live.
- **HarfBuzz (`rustybuzz`) per l'impaginazione**: legature e script
  complessi, ma una dipendenza grande per un uso che chiede solo crenatura.
- **Font di ripiego per i caratteri mancanti**: un font in più per ogni
  alfabeto, e lettere di stili diversi nello stesso ricamo.
