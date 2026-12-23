# Registro delle decisioni (ADR)

[English](README.md) · Indice italiano, che fa fede.

Ogni decisione architetturale ha un file numerato. Una decisione accettata non si
modifica: la si sostituisce con un nuovo ADR che la cita. Del vecchio ADR cambia
solo la riga di stato: «Sostituito da ADR NNNN». Modello:
[0000-template.md](0000-template.md).

## Quando serve un ADR

- La decisione costerebbe cambiare dopo: struttura, dati, sicurezza, hosting,
  contratti pubblici, dipendenze portanti.
- Più agenti o persone devono rispettarla senza ridiscuterla.
- Ci sono alternative serie scartate, e il motivo va ricordato.

Una scelta locale e reversibile non serve un ADR: basta il piano della fase.

## Stati

`Proposto` → `Accettato` → (eventualmente) `Sostituito da ADR NNNN`.
Un ADR proposto e rifiutato diventa `Rifiutato`, con il motivo.

| ADR | Titolo | Stato |
|---|---|---|
| [0001](0001-metodo-di-lavoro.md) | Metodo di lavoro: ADR, roadmap a fasi, orchestrazione per livelli | Accettato |
| [0002](0002-stanza-pulita.md) | Il repository è la stanza pulita | Accettato |
| [0003](0003-ui-rust-egui.md) | UI in Rust con egui ed eframe, desktop e web dallo stesso codice | Accettato |
| [0004](0004-workspace-e-confini.md) | Workspace cargo e confini fra crate | Accettato |
| [0005](0005-formati-in-rust.md) | Formati in Rust, con il convertitore TS come oracolo | Accettato |
| [0006](0006-modello-e-punti.md) | L'oggetto è la fonte di verità; i punti sono derivati e deterministici | Accettato |
| [0007](0007-licenza-agpl.md) | Licenza AGPL-3.0, Plus fuori dal repository | Accettato |
| [0008](0008-ia-e-mcp.md) | IA: provider intercambiabili, MCP solo sul desktop, rete solo su scelta | Accettato |
| [0009](0009-toolchain-e-dipendenze.md) | Toolchain e dipendenze fissate | Accettato |
| [0010](0010-aritmetica-deterministica.md) | Aritmetica deterministica nel motore di punti | Accettato |
| [0011](0011-formati-macchina.md) | Formati macchina: contratto, oracolo e attribuzioni | Accettato |
| [0012](0012-anteprima-punti-e-file.md) | Anteprima dei punti con wgpu e file nell'app | Accettato |
| [0013](0013-documento-e-comandi.md) | Modello del documento, comandi e Annulla | Accettato |
| [0014](0014-formato-nativo-ric.md) | Formato nativo `.ric` | Accettato |
| [0015](0015-interfaccia-editor.md) | Interfaccia dell'editor | Accettato |
| [0016](0016-booleane-e-offset.md) | Booleane e offset in `ricuci-geom` | Accettato |
| [0017](0017-contorni-fori-controllo.md) | Contorni, fori legati, unione, zone e controllo cucitura | Accettato |
| [0018](0018-budget-di-lavoro.md) | Budget di lavoro della geometria e determinismo con la cache | Accettato |
| [0019](0019-testo-ricamabile.md) | Testo ricamabile | Accettato |
| [0020](0020-applique-guidato.md) | Appliqué guidato | Accettato |
| [0021](0021-rete-e-librerie-di-font.md) | Rete e librerie di font | Accettato |
| [0022](0022-divisione-su-piu-telai.md) | Divisione su più telai | Accettato |
| [0023](0023-macchine-invio-coda.md) | Macchine, compatibilità, simulazione, invio e coda | Accettato |
| [0024](0024-schede-e-stampa-pdf.md) | Schede e stampa 1:1 in PDF | Accettato |
| [0025](0025-primo-avvio-macchine-impostazioni.md) | Primo avvio, modelli di macchina, impostazioni e Home | Accettato |
| [0026](0026-libreria-fili-e-disegni.md) | Libreria dei fili e dei disegni | Accettato |
| [0027](0027-conversione-in-blocco.md) | Conversione in blocco | Accettato |
| [0028](0028-cronologia-delle-versioni.md) | Cronologia delle versioni | Accettato |
| [0029](0029-lavoro-fuori-dal-thread.md) | Lavoro fuori dal thread dell'interfaccia | Accettato |
| [0030](0030-import-svg-e-forme-grandi.md) | Import SVG e forme di migliaia di vertici | Accettato |
| [0031](0031-pubblicazione-dal-repository-interno.md) | Pubblicazione dal repository interno | Accettato |
