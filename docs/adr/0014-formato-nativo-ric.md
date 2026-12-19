# ADR 0014 — Formato nativo `.ric`

- **Stato**: Accettato (2026-12-19, con il piano della P5)
- **Data**: 2026-12-19

## Contesto

L'ADR 0006 rimanda alla P5 il formato del file nativo. I formati macchina
perdono gli oggetti: solo il file nativo conserva geometria e parametri. La
DoD della P5 chiede che il file faccia il giro salva → apri senza perdite.

- Il modello da salvare è quello dell'ADR 0013: mm `f64`, nodi, parametri del
  motore, fili, telaio, blocchi di punti importati.
- Il file arriva dall'utente, sul desktop e nel browser: è input non fidato,
  come i formati macchina (ADR 0011).
- I crate core non leggono l'orologio né fanno I/O (ADR 0004): ricevono e
  restituiscono byte.
- `serde` 1.0.230, `serde_derive` e `serde_json` 1.0.157 sono già nel
  `Cargo.lock` (da `cargo_metadata`). `serde_json` scrive i `f64` con la
  rappresentazione più corta che si rilegge uguale; con la feature
  `float_roundtrip` li rilegge al bit.
- Il mockup chiama i disegni `Rosa canina.ric`.
- La spec del PES v11 con oggetti è incompleta
  (`spec/formats/pes-v11-objects.md`).

## Decisione

1. **JSON UTF-8** con estensione `.ric`, scritto e letto da
   `ricuci_doc::native`:
   - `save(&Document, &SaveMeta) -> Vec<u8>`;
   - `load(&[u8]) -> Result<Document, NativeError>`.
2. **Dipendenze**: `serde` (feature `derive`) e `serde_json` (feature
   `float_roundtrip`) in `ricuci-doc`, alle versioni del lockfile.
3. **Involucro**:
   `{ "format": "ricuci", "version": 1, "saved_at": "…", "app": "…",
   "document": { … } }`.
   - `saved_at`: data UTC in ISO 8601, passata dall'app in `SaveMeta`.
   - `app`: versione dell'app che ha salvato.
   - `version` è la versione maggiore del formato. Una versione diversa dà
     `NativeError::UnsupportedVersion` con il numero letto.
4. **Determinismo**: stesso documento e stesso `SaveMeta`, stessi byte.
   - Campi in ordine fisso (ordine delle strutture), niente mappe con ordine
     variabile.
   - JSON compatto, con un a capo finale.
5. **Lettura come input non fidato**:
   - più di 64 MiB → `NativeError::TooLarge`, prima di analizzare;
   - `format` diverso da `"ricuci"` → `NativeError::NotRicuci`;
   - JSON non valido o tipi sbagliati → `NativeError::Malformed` con la
     posizione;
   - campi sconosciuti ignorati: un file di una versione minore successiva
     si apre;
   - dopo la lettura si controllano i limiti dell'ADR 0013 (oggetti, nodi,
     coordinate), i numeri finiti e i parametri del motore
     (`NativeError::Invalid` con il motivo);
   - nessun panic su qualunque input; `serde_json` limita già la
     profondità a 128 livelli.
6. **Senza perdite**: `load(save(doc)) == doc` per ogni documento valido, e
   `save(load(save(doc)))` dà gli stessi byte.

## Conseguenze

- Il file si legge e si confronta a occhio: utile nei test e nelle segnalazioni
  degli utenti.
- I file con molti punti importati sono grandi (circa 30 byte per punto); a
  questa scala va bene. Una compressione si valuta in P9, con la cronologia.
- Ogni cambio del modello che non è un campo nuovo facoltativo richiede la
  versione 2 e una conversione dalla 1.
- Il PES v11 con oggetti resta un'esportazione futura, quando la spec sarà
  completa.

## Alternative scartate

- **PES v11 con oggetti come formato nativo**: spec incompleta, e non ha
  posto per i nostri parametri (nodi Auto, qualità, impostazioni).
- **Formato binario nostro**: più compatto, ma illeggibile e con un lettore
  da scrivere e da rendere robusto a mano; nessun vantaggio a questa scala.
- **TOML** (già usato per i testi): la resa dei numeri non garantisce il giro
  esatto dei `f64` e le liste annidate di nodi sono scomode.
- **JSON scritto a mano senza `serde`**: più codice da mantenere e da rendere
  robusto, per lo stesso risultato.
