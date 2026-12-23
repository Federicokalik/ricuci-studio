<!-- English translation of ../00-VISIONE.md. The Italian file is the reference. -->

# 00 — Vision

## The problem

Today, anyone who embroiders with a machine chooses between two worlds. Simple
programs, such as PE-DESIGN, are accessible but hold back people who are
growing. Professional programs, such as Wilcom, are powerful but expensive and
difficult. The study of 10 real tasks on PE-DESIGN 11
(`docs/ricerca/flussi-pe-design.md`, internal document, not published) shows
six problems that keep coming up:

- settings apply to the next object, not to the selected one;
- commands are disabled without saying why;
- one idea becomes many elements to manage;
- there is no check before stitching;
- the user has to know by themselves about hoops, appliqué stops and
  re-assembly;
- the program asks for installs with a restart while you are working.

Ricuci today is a universal converter (ricuci.app): it reads 13 formats and
writes 10, in the browser, on the desktop, and from the command line. It cannot
yet create or edit an embroidery.

## Goals

1. **Our own stitch engine**: running stitch, satin column and fill within the
   tolerances of `spec/DIRETTIVE-MOTORE.md` §8 (internal document, not
   published) on all samples (P2).
2. **All brands, in Rust**: 13 formats read and 10 written, with the same
   results as the TS converter v0.4.0 (P3).
3. **Fast everywhere**: 50,000 stitches at ≥ 60 fps on the desktop and ≥ 30 fps
   in the browser, from the same code (P4).
4. **Design from scratch**: line, satin column, fill and shapes on an empty
   hoop, with Undo, in Simple and Expert mode (P5).
5. **Stitch check on the design**: density, satin stitches that are too long,
   jumps without a trim, holes and joins, with one-click fixes (P6).
6. **From design to machine**: lettering, guided appliqué, multiple hoops,
   sending to USB or a folder (P7–P8).
7. **AI for everyone**: advice on parameters, “Describe and create”, from photo
   to embroidery, with Plus, your own key, a local model or MCP (P10).

## Non-goals

- **Copying PE-DESIGN or Wilcom.** They are inspiration. Workflows, names, texts
  and content belong to Ricuci (ADR 0002).
- **Brother content.** No Brother fonts, library designs, motifs or fills.
  Ricuci has its own.
- **Stitches identical to PE-DESIGN.** What counts are the measurable
  properties, not stitch-by-stitch matching (`spec/DIRETTIVE-MOTORE.md` §1,
  internal document, not published).
- **Plus in this repository.** The AI endpoint and the monthly content live
  elsewhere (ADR 0007).
- **Mandatory cloud.** No account is needed to use the app, and no dongle. The
  network is used only when the user chooses it (ADR 0008).
- **Wi-Fi sending to machines** until the protocol is verified. USB and folder
  are the safe path.

## People

| Persona | Who they are | What they want |
|---|---|---|
| Beginner | Has a home single-needle machine and a few downloaded embroideries | Write a name, resize a design, know it will turn out well before sewing |
| Experienced hobbyist | Digitizes on their own, uses multiple hoops and appliqué | Control over density, reinforcements and stitch order, without switching programs |
| Workshop | Produces garments for clients, often on machines of different brands | Batch conversion, production queue, job sheet, quotes |
| Content creator | Sells embroidery files or embroidered garments | Clean designs, a clear license, formats for all brands |

## Principles

- **One idea, one object.** Technical details stay inside the object and do not
  become separate elements (ADR 0006).
- **What you choose applies to what you have selected**, and the app says so.
- **A disabled command explains why** and how to enable it.
- **Checking is continuous**, with traffic-light markers on the design, not an
  error at the end.
- **Clean room**: behavior comes from the spec, written in our own words, never
  from someone else's code (ADR 0002).
- **Everything local by default**: the AI uses a server only if the user
  chooses to (ADR 0008).
- **Deterministic**: same design, same stitches, on every platform (ADR 0006).

## Success measures

| Measure | Target | How it is measured |
|---|---|---|
| Engine fidelity | 15 of 15 cases within tolerance | Tests on the samples in `samples/pe11/` (internal document, not published) (P2) |
| Format parity | 13 reads and 10 writes identical to the TS converter | Tests on the golden files (P3) |
| Smoothness | ≥ 60 fps native, ≥ 30 fps web, 50,000 stitches | Frame counter (P4) |
| First embroidery from scratch | A rectangle with fill, exported to PES and DST in less than 1 minute | Live run (P5) |
| Errors before sewing | Every stitch-check case has a test | Check suite (P6) |
