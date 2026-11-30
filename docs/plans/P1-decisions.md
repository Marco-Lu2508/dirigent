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

## History (`P1-history*.md`)

| Question | Decision |
|---|---|
| History source id equals catalog id? | Yes, always (`prime-agent`, `claude-code`, ...). |
| Catalog database location | A separate, rebuildable SQLite file under `<data_dir>/index/`, not tables in `dirigent-store`. |
| Who reads Prime and Hermes history? | `dirigent-history` (H6, H16) for local files and `state.db`; `dirigent-hermes` (P1-hermes H6) only for remote transcripts over the gateway. |
| "Open in Dirigent" | Depends on P1-conversation resume (CV-25); until then history is read-only. |
| CJK tokenisation | Follow-up after P1, not part of H20. |
| Prime layouts | H6 reads both the flat `sessions/<uuidv7>.jsonl` layout (primary) and the older per-cwd folders. |
| Fixture wording | Synthetic fixtures only, modelled on the real formats; FEATURES SES-02 and ARCHITECTURE section 9 are reworded. |

## Prime (`P1-prime*.md`)

| Question | Decision |
|---|---|
| Share the user's Prime daemon or own one? | Dirigent starts and owns its own daemon (socket under the data directory) by default; attaching to an existing user daemon is an explicit setting. |
| Sandbox containers and the same-user socket check | In P1 the native Prime driver runs on the host only; a sandboxed Prime session uses the generic ACP path. |
| Adopting a sub-agent as a Dirigent session | View only in P1 (attach and read); no adoption. |
| Fixture refresh | Fixtures stay pinned to the tested release (0.10.5); the nightly real-binary job tests the latest stable release and reports drift. |
| `TranscriptReplaced` | Approved as an appended snapshot event: stored events are never rewritten, the derived transcript is replaced from the snapshot, and the UI shows that it was re-synchronised. |
| Dependency | Mirror the wire types in `dirigent-prime::wire`; `pa-types` only as a pinned git dev-dependency for conformance tests. |

## Hermes (`P1-hermes*.md`)

| Question | Decision |
|---|---|
| Remote instances | Over SSH (tunnel to the remote gateway); the API server with `API_SERVER_KEY` is optional later. |
| Adding memory entries | Edit and delete through Hermes' API only; Dirigent never writes Hermes' memory files directly. |
| Profiles | One Hermes agent in the catalog with a profile picker per session. |
| Viewer crash | Resume into a new session in P1; in-place reconnect later. |
| Version support | Minimum Hermes 0.23.3, features detected through `runtime.describe`. |
| Sub-agent list updates | Subscribe where the gateway pushes; otherwise poll every 2 s, only while the panel is visible. |
| Code translated from Hermes | Listed in `THIRD_PARTY_NOTICES.md` (MIT) by the task that translates it. |
| Free-text clarify before the question item exists | Not needed: the question item is part of the shared contract change. |

## Shared contracts

Several plans propose changes to `dirigent-types`, `dirigent-protocol`, `dirigent-drivers` and `dirigent-store`
(including two different `0002` migrations). They are merged into one contract change (P1-C0,
[P1-contracts.md](P1-contracts.md)) before any builder starts on them; migrations are numbered in that change.
