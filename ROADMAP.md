# Roadmap

**English** · [Italiano](ROADMAP.it.md)

Ricuci Studio grows in phases. Each phase has deliverables and a definition of
done that a test or a live run proves (see [AGENTS.md](AGENTS.md), «How we
work»). This page is the public summary; the maintainer keeps the detailed
plans.

```mermaid
flowchart LR
    P0["P0<br/>Decisions on paper"]:::done --> P1["P1<br/>Skeleton and gate"]:::done
    P1 --> P2["P2<br/>Stitch engine v1"]:::done
    P2 --> P3["P3<br/>Formats in Rust"]:::done
    P3 --> P4["P4<br/>Hoop and preview"]:::done
    P4 --> P5["P5<br/>Basic editor"]:::done
    P5 --> P6["P6<br/>Boolean geometry<br/>and stitch check"]:::done
    P6 --> P7["P7<br/>Lettering and appliqué"]:::done
    P7 --> P8["P8<br/>Production"]:::done
    P8 --> P9["P9<br/>Management"]:::done
    P9 --> A1["A1<br/>Public alpha 0.0.9"]:::now
    A1 --> P10["P10<br/>AI"]:::next
    P10 --> P11["P11<br/>Languages and inches"]:::next
    classDef done fill:#2f7d4a,stroke:#2f7d4a,color:#ffffff
    classDef now fill:#e5482d,stroke:#e5482d,color:#ffffff
    classDef next fill:#f1eee6,stroke:#8e8a80,color:#17150f
```

## Done

| Phase | What it brought | Closed |
|---|---|---|
| P0 | Vision, architecture, UI direction, the first ADRs | 2026-12-13 |
| P1 | Cargo workspace, CI, the gate, native and web skeleton | 2026-12-14 |
| P2 | Stitch engine: running stitch, satin column, fill, deterministic | 2026-12-14 |
| P3 | 13 machine formats read and 10 written, checked against an oracle | 2026-12-18 |
| P4 | Hoop and stitch preview with wgpu, realistic thread | 2026-12-18 |
| P5 | Editor: tools on the hoop, properties, sequence, `.ric` files, Undo | 2026-12-19 |
| P6 | Boolean geometry, holes under overlaps, stitch check, density map | 2026-12-19 |
| P7 | Lettering and monograms, online font libraries, guided appliqué | 2026-12-22 |
| P8 | Split over several hoops, simulation, work sheets and 1:1 print, sending to the machine, production queue | 2026-12-23 |
| P9 | First start with 171 machine models, thread and design library, batch conversion, version history, settings, SVG import, work off the interface thread | 2026-12-23 |

## Now

- **A1 — Public alpha 0.0.9.** This repository, its history and its
  documentation in English and Italian; binaries for Windows, Linux and macOS;
  the web demo.

## Next

- **P10 — AI.** The same AI features for everyone, with the provider the user
  chooses (Plus, own key, local model); an MCP server on the desktop with
  permissions per tool; «Describe and create»; from a photo to vector to
  embroidery.
- **P11 — Languages and inches.** The interface and the PDF sheets in English,
  French, German and Spanish; measures in inches.
- **In parallel — new samples and specs** for the cases the engine does not
  cover yet, produced in the clean-room process (ADR 0002).
