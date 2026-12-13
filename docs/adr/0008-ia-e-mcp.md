# ADR 0008 — IA: provider intercambiabili, MCP solo sul desktop, rete solo su scelta

- **Stato**: Accettato (2026-12-13)
- **Data**: 2026-12-13

## Contesto

Il Brief (`docs/ui/mockup/Brief.dc.html`) mette l'IA in tre punti: consigli sui
parametri, «Descrivi e crea», da foto a ricamo. Le funzioni IA sono identiche per
tutti; cambia solo chi fornisce il modello. Ricuci promette di funzionare tutto
in locale.

## Decisione

- Un'**interfaccia provider** unica nell'app, con quattro modi:
  - **Plus**: endpoint di Ricuci, senza configurazione (servizio esterno, ADR
    0007);
  - **chiave propria** dell'utente per un provider;
  - **modello locale** (Ollama, LM Studio, llama.cpp);
  - **MCP**: l'assistente dell'utente usa Ricuci come strumento.
- **Rete solo su scelta**: nessuna chiamata finché l'utente non sceglie un
  provider. Niente telemetria di default.
- **Chiavi API**: portachiavi del sistema sul desktop; sul web solo in sessione,
  salvo scelta esplicita. Mai in log, file dei disegni o messaggi di errore.
- **Chiave propria sul web**: solo per i provider che accettano chiamate dal
  browser (CORS), verificati uno per uno. Altrimenti solo desktop.
- **MCP solo sul desktop**: un browser non può fare da server MCP.
- **Permessi MCP per strumento**: modifica del disegno su «Chiedi» di base, invio
  alla macchina su «No». Prima di ogni modifica fatta da un agente l'app salva
  una versione in Cronologia.
- I prompt e la pulizia dei risultati stanno nell'app: Plus vende comodità, non
  risultati migliori. Con MCP e modelli locali l'app avvisa che la qualità
  dipende dal modello.

## Conseguenze

- Le funzioni IA si sviluppano una volta sola per tutti i provider (P10).
- Serve una verifica CORS per provider prima di promettere la chiave propria sul
  web.
- Il server MCP vive nell'app desktop e riusa i crate core.

## Alternative scartate

- **Solo Plus**: lega le funzioni al pagamento e contraddice «tutto in locale».
- **Chiamate dirette al provider sempre dal browser**: molti provider le
  rifiutano (CORS) ed espongono la chiave.
- **MCP anche sul web tramite un server di Ricuci**: porterebbe i disegni degli
  utenti su un server.
