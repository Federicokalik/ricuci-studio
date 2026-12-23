# Cataloghi dei fili

Dati dei cataloghi dei fili inclusi in Ricuci Studio (ADR 0026). Scaricati il
2026-12-23 con il permesso dell'utente, alle versioni fissate qui sotto. Le
tabelle Rust di `crates/ricuci-threads/src/catalogs.rs` si generano da questi
file con `cargo xtask threads`: non modificare i file a mano.

| Cartella | Fonte | Versione | Licenza | File |
|---|---|---|---|---|
| `inkstitch/` | [Ink/Stitch](https://github.com/inkstitch/inkstitch), cartella `palettes/` | commit `17704fb6ee8b0a73c3695f03b7f642389852b091` | GPL-3.0-or-later (`inkstitch/LICENSE`) | 70 palette `.gpl` |
| `kxstitch/` | [KXStitch](https://invent.kde.org/graphics/kxstitch), cartella `schemes/` | commit `cc0743a5ccbf03601b2ec5eb9e4f662e9d08feee` | GPL-2.0-or-later (`kxstitch/COPYING`), usata come GPL-3.0 | `dmc.xml`, `anchor.xml`, `madeira.xml` |

- Ricuci Studio è AGPL-3.0-or-later: questi dati, sotto GPL-3.0 o successiva,
  si combinano con il programma (GPLv3 §13, AGPLv3 §13). Le fonti sono citate
  in `NOTICE`.
- Escluse da Ink/Stitch: `Anchor` e `DMC` (KXStitch ha più codici),
  `Janome` e `Viking Palette` (ci sono già le tabelle dei formati,
  `ricuci-formats/src/charts/`, da pyembroidery, MIT), `RAL` (vernici, non
  fili).
- Le palette Brother di Ink/Stitch (Country, Embroidery) sono incluse per
  decisione dell'utente del 2026-12-23: vengono da un progetto aperto, non da
  software Brother (ADR 0002).
- Provenienza: la base di Ink/Stitch (2018) viene da un repository oggi
  rimosso e, con ogni probabilità, da un sito di cartelle colori senza licenza
  esplicita; Ink/Stitch la distribuisce sotto GPL. I KXStitch sono dati
  scritti dagli autori del progetto. I colori sono stime a schermo: gli
  equivalenti fra marchi restano approssimati (ADR 0026, punto 3).
- Inventario completo, con le fonti scartate e il motivo:
  `docs/ricerca/cataloghi-fili-2026-12.md`.
