# Roadmap

[English](ROADMAP.md) · **Italiano**

Ricuci Studio cresce per fasi. Ogni fase ha deliverable e una definizione di
fatto che si prova con un test o con un run live (vedi
[AGENTS.it.md](AGENTS.it.md), «Come lavoriamo»). Questa pagina è il riassunto
pubblico; i piani dettagliati li tiene il maintainer.

```mermaid
flowchart LR
    P0["P0<br/>Decisioni su carta"]:::done --> P1["P1<br/>Scheletro e gate"]:::done
    P1 --> P2["P2<br/>Motore di punti v1"]:::done
    P2 --> P3["P3<br/>Formati in Rust"]:::done
    P3 --> P4["P4<br/>Telaio e anteprima"]:::done
    P4 --> P5["P5<br/>Editor di base"]:::done
    P5 --> P6["P6<br/>Geometria booleana<br/>e controllo cucitura"]:::done
    P6 --> P7["P7<br/>Lettering e appliqué"]:::done
    P7 --> P8["P8<br/>Produzione"]:::done
    P8 --> P9["P9<br/>Gestione"]:::done
    P9 --> A1["A1<br/>Alpha pubblica 0.0.9"]:::now
    A1 --> P10["P10<br/>IA"]:::next
    P10 --> P11["P11<br/>Lingue e pollici"]:::next
    classDef done fill:#2f7d4a,stroke:#2f7d4a,color:#ffffff
    classDef now fill:#e5482d,stroke:#e5482d,color:#ffffff
    classDef next fill:#f1eee6,stroke:#8e8a80,color:#17150f
```

## Fatte

| Fase | Che cosa ha portato | Chiusa |
|---|---|---|
| P0 | Visione, architettura, direzione della UI, i primi ADR | 2026-12-13 |
| P1 | Workspace cargo, CI, il gate, scheletro nativo e web | 2026-12-14 |
| P2 | Motore di punti: filza, colonna satin, riempimento, deterministico | 2026-12-14 |
| P3 | 13 formati macchina in lettura e 10 in scrittura, verificati con un oracolo | 2026-12-18 |
| P4 | Telaio e anteprima dei punti con wgpu, filo realistico | 2026-12-18 |
| P5 | Editor: strumenti sul telaio, proprietà, sequenza, file `.ric`, Annulla | 2026-12-19 |
| P6 | Geometria booleana, fori sotto le sovrapposizioni, controllo cucitura, mappa densità | 2026-12-19 |
| P7 | Lettering e monogrammi, librerie di font online, appliqué guidato | 2026-12-22 |
| P8 | Divisione su più telai, simulazione, schede di lavoro e stampa 1:1, invio alla macchina, coda di produzione | 2026-12-23 |
| P9 | Primo avvio con 171 modelli di macchina, libreria di fili e disegni, conversione in blocco, cronologia delle versioni, impostazioni, import SVG, lavoro fuori dal thread dell'interfaccia | 2026-12-23 |

## Ora

- **A1 — Alpha pubblica 0.0.9.** Questo repository, la sua storia e la
  documentazione in inglese e italiano; binari per Windows, Linux e macOS; la
  demo web.

## Prossime

- **P10 — IA.** Le stesse funzioni IA per tutti, con il provider che l'utente
  sceglie (Plus, chiave propria, modello locale); un server MCP sul desktop con
  permessi per strumento; «Descrivi e crea»; da foto a vettoriale a ricamo.
- **P11 — Lingue e pollici.** Interfaccia e schede PDF in inglese, francese,
  tedesco e spagnolo; misure in pollici.
- **In parallelo — nuovi campioni e spec** per i casi che il motore non copre
  ancora, prodotti con il metodo della stanza pulita (ADR 0002).
