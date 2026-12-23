<!-- English translation of ../02-UI.md. The Italian file is the reference. -->

# 02 — Interface

Source: artifact «Ricuci Studio — v2» of 2026-12-13
((mockup interno, non pubblicato)). A copy of the files is in the
internal design mockup folder, read-only (internal design mockup, not published).
The project brief is `Brief.dc.html` in the same folder (internal design mockup, not published).

The mockup is HTML. The app uses egui (ADR 0003): we take its structure, flows,
texts and tokens, not its code.

## Principles

- **One interface, two depths.** A Simple / Expert switch («Semplice» / «Esperto») in the
  top bar, in the same file.
  - Simple: named tools, quality levels Leggera / Standard / Fitta (Light / Standard / Dense),
    fabric, guided control.
  - Expert: sequence, needle points, nodes, density, angle, reinforcements,
    compensation.
- **Docked or floating panels**, at the user's choice. Light and dark theme.
  Accent color.
- **Drawing from scratch in the editor.** Linea (Line), Colonna (satin column), Riempi (Fill)
  and Forme (Shapes) draw on the empty hoop. In Expert, the Nodi (Nodes) tool shows
  handles; each node is Auto, Curva (Curve) or Angolo (Angle).
- **Automatic holes and union**, with a warning and «Annulla» (Undo): an overlap of 0.4 mm
  under covered shapes; union of objects with the same thread and the same stitch
  that touch each other.
- **Keyboard**: command palette (⌘K / Ctrl+K) and shortcuts for every tool.

## Screens

| Mockup | Screen | Purpose | Phase |
|---|---|---|---|
| `Main.dc.html` | Editor · Simple ⇄ Expert | Hoop with zoom and pan; views Realistica (Realistic), Punti (Stitches) and Contorni (Outlines); stitch control with numbers on the design; density map; stitch-out preview with a player; command palette; AI suggestion for the object | P4–P6 |
| `Main-scuro.dc.html` | Editor · Expert · dark | Dark variant in Expert mode | P4 |
| `Main-flottante.dc.html` | Editor · floating panels | Panels over the hoop, frosted glass | P5 |
| `Nuovo.dc.html` | New design · empty hoop | Empty editor state, first tool | P5 |
| `Home.dc.html` | Home · new project | New from scratch, description, photo, text, large drawing, file; recent; machines; current month | P9 |
| `PrimoAvvio.dc.html` | First launch | Brand and hoop, level, appearance, search for embroideries already present | P9 |
| `Lettering.dc.html` | Lettering and monograms | Curved text with a minimum height per character, and a warning; monograms with a frame | P7 |
| `Applique.dc.html` | Guided appliqué | Trim on the hoop or on an already cut shape; machine stops; satin, scallop or zigzag edge | P7 |
| `Foto.dc.html` | From photo to embroidery | 5 steps: image, vector (AI or tracing), colors, stitches, review | P10 |
| `Descrivi.dc.html` | Describe and create · AI | Style, size, colors, only owned threads, embroiderability score, engine | P10 |
| `MultiTelaio.dc.html` | Split across several hoops | Smart cut and alignment marks | P8 |
| `Produzione.dc.html` | Simulate and work sheet | Simulation on different fabrics, quote per piece, A4 work sheet | P8 |
| `Invia.dc.html` | Send to machine | Sending by brand, with a compatibility check | P8 |
| `Coda.dc.html` | Production queue | Jobs queued per machine | P8 |
| `Stampa.dc.html` | Placement print | 1:1 templates | P8 |
| `Libreria.dc.html` | Library · threads and designs | Thread drawer, equivalents across brands, designs | P9 |
| `Converti.dc.html` | Batch convert | Conversion with controls and reduction up to 80% | P9 |
| `Cronologia.dc.html` | Version history | Versions with comparison | P9 |
| `Impostazioni.dc.html` | Settings · plan and AI | General, Editor and shortcuts, Plan and AI («Piano e IA»), MCP server with permissions per tool, Updates | P9–P10 |
| `Mensile.dc.html` | The month at Ricuci · Plus | Monthly content: the screen is in the app, the content comes from Plus | P10 |

`canvas.json` sets the order and the groups: Editor; Creare (Create); Produrre (Produce);
Gestire (Manage); Crescere (Grow).

## Tokens

From the internal design mockup file `tokens.css` (internal design mockup, not published).
They are mapped to `egui::Visuals` and to constants in `ricuci-app` (P1).

### Colors

| Token | Light | Dark | Use |
|---|---|---|---|
| `acc` | `#E5482D` | `#E5482D` | Accent: primary action, selection, focus |
| `bg` | `#F3F1EC` | `#121210` | App background |
| `bg2` | `#E9E6DF` | `#1A1916` | Background of segmented controls |
| `stage` | `#E4E0D7` | `#0C0C0B` | Background around the hoop |
| `panel` | `#FBFAF7` | `#1C1B18` | Panels |
| `panel-solid` | `#FFFFFF` | `#24231F` | Fields, buttons |
| `ink` | `#17150F` | `#F1EEE6` | Main text |
| `ink2` | `#5A574F` | `#ADA99F` | Secondary text |
| `ink3` | `#8E8A80` | `#6E6A61` | Tertiary text, borders on mouse hover |
| `line` | `rgba(23,21,15,.10)` | `rgba(241,238,230,.09)` | Separators |
| `line2` | `rgba(23,21,15,.20)` | `rgba(241,238,230,.18)` | Control borders |
| `ok` | `#1A7A50` | `#46B985` | Correct state |
| `warn` | `#C8861F` | `#E0A33A` | Warning |
| `err` | `#C0392B` | `#E86F60` | Error |
| `sel` | `rgba(229,72,45,.10)` | `rgba(229,72,45,.16)` | Selection background |
| `glass` | `rgba(251,250,247,.74)` | `rgba(28,27,24,.72)` | Floating panels |

### Typography

- Interface: **Instrument Sans**, 13 px, line height 1.4.
- Editorial titles: **Instrument Serif**.
- Numbers, measures, uppercase labels: **IBM Plex Mono**, tabular figures.
- All three are OFL: they are included in the app with their license next to them (ADR 0007).

### Shapes and sizes

- Buttons 34 px (small: 28 px), radius 9 px (small: 7 px).
- Fields 30 px, radius 7 px, text in mono 12 px.
- Cards with radius 14 px. Chips and badges are pill-shaped.
- Hoop grid: lines every 2.5 mm (`line`) and every 10 mm (`line2`), only inside the
  field; the 2.5 mm lines disappear below 6 pt of spacing. Zoom 100% = real size
  (96 / 25.4 pt per mm). P1 decision: this is the 1:4 ratio of the «lines every 10 and 40 px»
  in the mockup.
- Focus always visible: a 2 px outline in the accent color.

## Result of the P1 test (2026-12-14)

Test required by ADR 0003, on egui 0.38 (P1 plan, internal document, not published).

- **OFL fonts**: Instrument Sans, Instrument Serif and IBM Plex Mono render well on
  desktop and in the browser. A test checks that every text in the catalog has glyphs
  (`crates/ricuci-app/tests/i18n_contract.rs`).
- **Accented text and IME**: «Ricamo è à» (Embroidery is à) reaches the name field on
  desktop (simulated keyboard) and in the browser (`insertText`, the IME route). A real
  IME for CJK languages was not tested; its glyphs are missing from our fonts (ADR 0009) → P7.
- **Accessibility**: on desktop, AccessKit exposes the Italian names of all controls and
  of the hoop to UI Automation. In the browser there is only a canvas with the screen
  reader of `web_screen_reader`: weaker, as foreseen by ADR 0003.
- **Web**: WebGPU is active on Chrome (real adapter); WebGL remains the fallback of
  egui-wgpu. Release bundle: wasm 6.8 MB, js 151 KB.
- **Frosted glass**: egui does not blur the background behind a panel (it only has the
  shadow). Floating panels will use the semi-transparent `glass` color, without blur → P5.
  - Research of 2026-12-14 for P5:
    - **egui 0.38** has no background blur. The egui PR #9300 is a draft and does not
      cover the web.
    - **No crate is ready for egui 0.38.** `egui_glass` (MIT) is the closest.
    - **Recommended route: our own module in `ricuci-app`**, with no new dependencies:
      - the canvas is drawn into an off-screen texture;
      - the fragment shader blurs it at 1/2–1/4 of the resolution;
      - the panels read the blurred texture by screen coordinates.
      It works on desktop, WebGPU and WebGL2.
    - **Limit**: it blurs only the canvas, not the other widgets.
    - MIT shaders (`egui_glass`, `liquid-glass-studio`) can be adapted, with the
      copyright notice.
    - **Excluded**: Shadertoy (CC BY-NC license) and system blur (`window-vibrancy`),
      which blurs only the desktop behind the window.
    - The name «Liquid Glass» belongs to Apple: it must not appear in the app's texts.
    - A fallback is always needed: a translucent panel without blur.
- **Icons**: none in P1. In P4, text labels are enough, as in the mockup for Vista (View)
  and Apri/Salva (Open/Save). The OFL or MIT icon set is chosen in P5, together with the
  tools. The web page has our own favicon (two crossing strokes in the accent color).

## Result of P4 (2026-12-18)

- **Views** Realistic, Stitches and Outlines in a segmented group at the top center of the
  hoop, as in the mockup; keys 1, 2, 3. On machine files, the Outlines view shows the
  stitch path (user's choice).
- **Realistic thread**: cylindrical volume, twist of the strands, ends that enter the
  fabric, soft shadow (user request).
- **Smooth zoom**: wheel, «+», «−», Ctrl + «+» / «−» and «Adatta» (Fit) animate in 0.18 s,
  with the point under the pointer fixed (user request).
- **Apri and Salva come…** (Open and Save as…) in the top bar, a menu with the 10 formats;
  messages at the bottom center of the hoop; a veil with «Rilascia il file per aprirlo»
  (Release the file to open it) while dragging.
- **Frame counter** at the top right, only in development mode.

## Result of P5 (2026-12-19)

- **Two layouts** as in the mockup: panels docked to the edges, or floating cards over
  the hoop, with frosted glass. Switch between them with the toggle in the header or with
  Shift+P. With floating cards, the view selector, the hints and «Adatta» (Fit) use the
  free space between the cards.
- **Simple / Expert**:
  - in Simple, tools have an icon and a name; the «Proprietà» (Properties) panel shows
    name, position and size, thread, stitch type, column width and «Qualità» (Quality):
    Leggera, Standard, Fitta;
  - in Expert there are only icons, plus Nodi (Nodes) and Misura (Measure), the stitch
    parameters and the Sequenza (Sequence) tab.
- **Tools on the hoop**:
  - Linea (Line), Colonna (Column) and Riempi (Fill) place a node per click and finish
    with Enter or a double click. While drawing, the stitches are already visible;
  - Forme (Shapes) draws Rettangolo (Rectangle), Ellisse (Ellipse) and Poligono (Polygon)
    by dragging, with Shift and Alt;
  - the selection has scale and rotation handles; the arrow keys move the object by
    0.1 mm (1 mm with Shift); Ctrl snaps to the grid;
  - each gesture is a single Undo step.
- **Trama** (stitch-out preview): one block per object, in the thread color, with a player
  that shows the previous and next color; behind the needle, the stitches appear faded.
  The estimated time uses 700 stitches per minute.
- **Command palette** (Ctrl+K): each action with its shortcut; a disabled command says why.
- **Icons**: the mockup's outlines, drawn as strokes; the missing ones are drawn in the
  same style.
- **Threads**: our own palette of 12 colors with Italian names, plus «Altro colore…»
  (Other color…).
- **Texts**: counts use the singular for one («1 colore», 1 color).
- **Left for later**: Tessuto (Fabric) in Simple mode (S1 or P8), Cuore (Heart) and
  Stella (Star) (P6, concave fill), double click on a stroke to add a node.

## Result of P6 (2026-12-19)

- **Automatic holes and union**, on in new designs and off in files opened from a machine:
  - a shape with the same thread and the same stitch as a touching fill joins it:
    «Stesso filo e stesso punto di «…»: ora è un solo oggetto, con un fissaggio e un taglio in meno.»
    (Same thread and stitch as «…»: now it is a single object, with one tie-off and one trim less.);
  - otherwise it makes the hole in the fills below:
    «Foro sotto «…»: i punti coperti non si cuciono, restano 0,4 mm di sormonto.»
    (Hole under «…»: the covered stitches are not sewn; a 0.4 mm overlap remains.);
  - the warning has «Annulla» (Undo); the hole follows the shape when it is moved.
- **Shapes**: Rettangolo (Rectangle), Ellisse (Ellipse), Poligono (Polygon), Cuore (Heart),
  Stella (Star) and Anello (Ring), in two columns. Concave and hollow shapes are filled.
- **Nodes**: also on multiple outlines (the hole of the Ring, the merged shapes);
  double click on a stroke adds a node without changing the curve.
- **Unisci (Union) and Sottrai (Subtract)** (Expert), from the palette and from Properties;
  disabled, with the reason shown. Subtract needs two objects: the one on top becomes the
  hole of the one below.
- **Controllo cucitura** (stitch check):
  - in Expert, the Controllo (Check) tab; in Simple, the card «Prima di ricamare»
    (Before embroidering) under Properties;
  - seven rules: overlapping layers, satin too wide, jumps without a trim, avoidable color
    changes, outside the hoop, identical objects kept separate, objects without stitches;
  - each problem has its own one-click fix; «Correggi tutto» (Fix all) applies them in one step;
  - numbered markers on the hoop and a traffic light («semaforo») in the status bar
    (Ctrl+Shift+C opens the check).
- **Density map** (key D, «Densità» (Density) next to the views): amber from 5, red from
  9 stitches per mm².
- **Properties**: «Spezza i punti lunghi» (Split long stitches) for satin (Expert); an
  object with several outlines is sewn only as a fill.
- **Left for later**: comparison with the «C» and donut samples of PE-DESIGN (S1); the rule
  values to be checked with S1.

## Result of P7 (2026-12-22)

- **Lettering and monograms** (key T, «Testo» (Text) in the toolbar; double click on a
  text to edit it):
  - six built-in fonts (Bebas Neue, Pacifico, Instrument Serif, Playfair Display, Caveat,
    IBM Plex Mono), each with its recommended height;
  - height, curve («Dritto» (Straight), «Arco» (Arc), «Arco giù» (Arc down),
    «Cerchio» (Circle)), spacing; stitch «Satin», «Riempito» (Filled) or «Contorno»
    (Outline); thread; kerning, reinforcement and tie-off between letters;
  - below the minimum height, a warning with «Porta a N mm» (Set to N mm); if the text does
    not fit in the design's hoop, the statistics show it;
  - monogram: three initials and four frames («Ovale» (Oval), «Diamante» (Diamond),
    «Scudo» (Shield), «Foglie» (Leaves)) that fit the letters.
- **Other fonts**: Google Fonts and Fontsource, with search by name and by type; on first
  use, the consent, with the library's terms and privacy policy; «Dal computer» (From
  computer) for TTF and OTF files; «I miei caratteri» (My fonts). A missing font is
  downloaded again from the text's Properties.
- **Guided appliqué** (key P): Cuore (Heart), Stella (Star), Cerchio (Circle) or Lettera
  (Letter); trim on the hoop or on an already cut shape; satin, scallop or zigzag border;
  the steps one by one, with stops and a sample fabric; «Esporta forma di taglio» (Export
  cutting shape) as SVG; «Inserisci nel disegno» (Insert into design) in a single Undo step.
- **Zoom**: Ctrl + wheel follows the pointer without jumps; after a pointer move, the view
  glides and stops.
- **Left for later**: comparison of the satin of the letters with PE-DESIGN (S1); a
  byte-identical copy, between web and desktop, of files that contain texts, to be redone
  at the first push.
