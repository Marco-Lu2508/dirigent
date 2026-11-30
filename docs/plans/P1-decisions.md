# Phase 1 decisions

Answers to the open questions raised by the P1 design plans. Builders follow these; the plans refer here.

## Catalog (`P1-catalog*.md`)

| Question | Decision |
|---|---|
| Hermes through the community npm bridge? | No. Hermes is detected on `PATH` only, with a link to the official install ([ADR 0001](../adr/0001-npm-managed-agents.md)). |
| Sandbox endpoint: CLI or `bollard`? | `bollard` against a configured endpoint; host sockets refused by default ([ADR 0002](../adr/0002-sandbox-endpoint.md)). |
| Agent API keys at rest? | A minimal secrets module lands in P1: XChaCha20-Poly1305 with a key file (mode 0600) under `<data_dir>/secrets/` or `DIRIGENT_SECRET_KEY`; values are write-only from the browser's point of view and never logged. |
| Node.js: download or bake in? | Download on first npm install, verified by checksum; optional bake-in through a seed directory (`WITH_NODE=true`). |
| Who reviews pins? | The reviewer re-checks every changed pin against its live source with the pin checker before merging; the pull request lists source URLs. |

## Conversation (`P1-conversation*.md`)

| Question | Decision |
|---|---|
| ENG-01 run output before the terminal exists? | A read-only output pane in P1; the PTY terminal (ENG-06, P2) replaces it. |
| Steering on generic ACP? | Not offered; native drivers (Prime, Hermes, Pi) implement it where the agent supports it. |
| Permanent delete or a trash? | Permanent delete behind a confirmation; archive is the reversible option. |
| Attachment limits? | 10 MiB per image, 25 MiB per message. |
| CHAT-03 wording | FEATURES.md now says the agent receives the forked history as replayed context. |
| Agents inherit `DIRIGENT_TOKEN`? | Fixed in P0-T12: agent processes never inherit `DIRIGENT_*` variables. |

## Shared contracts

Several plans propose changes to `dirigent-types`, `dirigent-protocol`, `dirigent-drivers` and `dirigent-store`
(including two different `0002` migrations). They are merged into one contract change before any builder starts on
them; migrations are numbered in that change.
