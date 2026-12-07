# Dirigent feature specification

This is the contract the implementation is built and reviewed against. Every feature has an ID that branches, pull
requests, tests and the parity audit refer to.

- **Origin:** `C` = exists in Codeg (v0.50.1), `G` = exists in GooeyPi (v1.1.21), `N` = new in Dirigent.
  Codeg and GooeyPi are references for behaviour, not code to copy (see [THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md)).
- **Phase:** see [ROADMAP.md](ROADMAP.md). A feature counts as done only with UI, API, tests and user documentation.
- **Done when:** the acceptance criterion the verifier checks. Criteria for P3 to P5 are refined when their phase is
  planned; they may get stricter, never looser.

## Scope

Dirigent is a server plus a browser UI. **Out of scope for v1:** native desktop apps (Tauri/Electron), mobile apps,
desktop pets, OS URL schemes, tray or menu-bar background modes, and vendor accounts or vendor catalogs (for example a
SpaceRing sign-in or a proprietary harness marketplace). Open registries (ACP registry, MCP registry) replace vendor
catalogs. Desktop notifications become Web Push.

---

## 1. Agents and drivers (`AGT`)

| ID | Feature | Origin | Phase | Done when |
|---|---|---|---|---|
| AGT-01 | **Generic ACP driver**: runs any ACP agent over stdio (initialize, session/new, prompt, cancel, close, load where offered), answers permission requests, serves the client fs/terminal capabilities, passes MCP servers through | C | P0 | A scripted fake ACP agent and one real agent complete a prompt with tool calls, a permission request and a cancel, end to end from the browser |
| AGT-02 | **Built-in agent catalog**: Claude Code, Codex, OpenCode, Gemini CLI, OpenClaw, Cline, Hermes Agent, CodeBuddy, Kimi Code, Pi, Grok, Cursor, DeepSeek, Qoder, Antigravity, Kiro, ZCode, Trae, Command Code, MiniMax Code, oh-my-pi, Prime Agent. Install, pin and update per agent; preflight check; terminal and agent auth flows | C, G, N | P1 | Every catalog entry installs into a clean container, passes its preflight check and shows its own login flow when unauthenticated |
| AGT-03 | **Custom agents**: from the ACP registry, from a distribution JSON (npx, uvx, binary archive) or from a free command line (which can wrap `ssh` or `docker exec -i`) | C, N | P1 | An agent defined only by a command line runs a full turn; a registry entry installs with one click |
| AGT-04 | **Native Prime Agent driver** over Prime's daemon protocol (`pa-types`, `pa-daemon`): attach and detach with snapshots, agents roster, sub-agent tree from the RLM ledger, goals, heartbeats, autonomous mode and budgets, refinement state, compaction commands, live model and thinking-level switch, exports, factory activity, session resume | N | P1 | A Prime session survives a browser reload and a server restart, shows its live sub-agent tree, and can be resumed, steered and compacted from the UI |
| AGT-05 | **Native Hermes Agent driver**: `hermes acp` plus Hermes-specific extensions (skills, memory, cron jobs, profiles, delegation and sub-agents, edit approval and elicitation, provider and model catalog), history from Hermes' session database, optional remote Hermes over its API server | C (partial), N | P1 | Skills, memory entries, cron jobs and profiles of a Hermes instance are listed and editable; a Hermes session started elsewhere appears in history and can be resumed |
| AGT-06 | **Native Pi and oh-my-pi drivers** over their JSONL RPC: models, sessions, OMP plugins, commands, approval controls and child-agent history | G | P1 | OMP child-agent history is readable next to the open parent conversation |
| AGT-07 | **Process isolation**: one OS process per agent session, crash isolation with restart and backoff, resource limits, optional sandbox container per workspace through a configured container endpoint (never the host's Docker socket) | N | P0 (process), P1 (container) | Killing an agent process marks only that session failed; a sandboxed workspace cannot read paths outside its mount |
| AGT-08 | **Model, reasoning and fast-mode pickers** fed from each agent's own catalog; provider credentials stay with the agent | C, G | P1 | Switching model or reasoning level mid-session takes effect on the next turn for every agent that supports it |

## 2. Conversation (`CHAT`)

| ID | Feature | Origin | Phase | Done when |
|---|---|---|---|---|
| CHAT-01 | **Streaming conversation**: Markdown, highlighted code, reasoning summaries, tool-call cards (running, done, failed), live diffs, plans, retries, interactive replies (questions, forms, permission prompts) | C, G | P0 | All ACP `session/update` kinds render; a 2,000-token reply streams within the latency budget |
| CHAT-02 | **Queue and steer** while an agent works, with configurable shortcuts | C, G | P1 | A queued message runs after the turn; a steer message reaches a running turn on agents that support it |
| CHAT-03 | **Fork and rewind**: fork a conversation from any finished reply, edit from a message; the agent of the fork receives the earlier history as replayed context, the source session stays untouched | C | P1 | A fork opens as its own session with the history up to the chosen reply |
| CHAT-04 | **Attachments**: pasted or dropped images (PNG, JPEG, GIF, WebP) for vision models, files, selected terminal output | C, G | P1 | An image reaches a vision model; non-vision models get a clear refusal instead of a silent drop |
| CHAT-05 | **Context meter and compaction** controls | C, G | P1 | The meter matches the agent's own usage report; manual compaction works on agents that offer it |
| CHAT-06 | **Quick messages** (saved prompt snippets) | C | P2 | Snippets are insertable from the composer and the command palette |
| CHAT-07 | **Generative UI**: cards, tables and charts rendered from structured agent output | C | P4 | A documented JSON spec renders all component kinds; invalid specs fall back to text |

## 3. Sessions and history (`SES`)

| ID | Feature | Origin | Phase | Done when |
|---|---|---|---|---|
| SES-01 | **Persistent sessions**: resume, rename, archive, restore, delete, grouped by project | C, G | P1 | All operations work across a server restart |
| SES-02 | **Cross-agent history aggregation**: read every supported agent's own session store into one transcript model (Claude Code, Codex, Gemini CLI, OpenCode, Pi, oh-my-pi, Prime Agent, Hermes Agent, Kiro, Cursor, Grok, DeepSeek and the rest of AGT-02) | C, N | P1 | Each parser passes fixture tests built from synthetic session files modelled on the real formats (never copied user data); unknown fields never crash a parser |
| SES-03 | **Full-text search** over all sessions with filters (agent, project, model, date) | C | P1 | 100,000 indexed sessions answer within the search budget |
| SES-04 | **Tags, `@session` mentions and sharing** | C, G | P2 | A mention links the session; tags filter the sidebar and search |
| SES-05 | **Export** as Markdown, JSONL and HTML | N | P2 | Exports re-import losslessly where the format allows |

## 4. Multi-agent work and orchestration (`MA`)

| ID | Feature | Origin | Phase | Done when |
|---|---|---|---|---|
| MA-01 | **Activity view**: running, finished, failed and waiting-for-input work across all agents; clear handled items | G | P1 | State changes appear within one second; cleared items stay cleared after reload |
| MA-02 | **Delegation**: `@agent` hands a sub-task to a different agent; agents run side by side and stream progress into the parent conversation | C | P3 | A Codex sub-task started from a Claude Code session reports back into the parent |
| MA-03 | **Agent-to-agent sessions**: agents create and message sessions for parallel work | G, N | P3 | An agent-created session is visible, attributable and stoppable by the user |
| MA-04 | **Tasks (kanban)**: each task runs unattended in an isolated git worktree; the user reviews and approves the result; optional auto-pickup of issues and PRs | C | P3 | A task's changes never touch the main worktree before approval |
| MA-05 | **Automations**: a saved composer runs headless on a cron schedule or on demand, with run history, pause and resume, timezone | C, G | P3 | Schedules fire with no browser open and survive restarts |
| MA-06 | **Personal agent**: a long-lived assistant with persona, rules and memory on a configurable brain agent; hands work out as tasks or conversations; compacts its timeline | C | P3 | The personal agent keeps continuity across brain switches and context compaction |
| MA-07 | **Prime heartbeats and goals** managed next to Dirigent schedules | G, N | P3 | Heartbeats can be created, paused and inspected from the UI |
| MA-08 | **Ask-user capability**: an agent asks a small set of structured questions in a dialog | G | P3 | Answers reach the agent; dismissing returns a clean "no answer" |

## 5. Engineering loop (`ENG`)

| ID | Feature | Origin | Phase | Done when |
|---|---|---|---|---|
| ENG-01 | **Projects**: add folders, group sessions, saved setup and run scripts | C, G | P1 | Scripts run in an integrated terminal with the project as working directory |
| ENG-02 | **Git**: status, diff, stage and unstage, restore with confirmation, commit with optional generated message, stash, branches, worktrees (create, switch, open as workspace) | C, G | P2 | Every operation matches the `git` CLI's result on a fixture repository |
| ENG-03 | **Diff viewer**: side by side and inline, word-level highlights | C | P2 | A 10,000-line diff renders within budget |
| ENG-04 | **Three-pane merge editor** | C | P2 | Conflicts from a fixture merge resolve into a committable result |
| ENG-05 | **Code editor**: Rust core (rope, tree-sitter), syntax highlighting, search and replace, multi-cursor basics | C | P2 | Editing a 50,000-line file stays within the keystroke budget |
| ENG-06 | **Terminals**: several tabs per session, server-side PTY, Rust VT emulation, attach highlighted output to the next prompt | C, G | P2 | `vim`, `htop` and a 256-colour test render correctly; output survives a browser reload |
| ENG-07 | **Files**: browser with previews (source, Markdown, images, PDF, Office), download | C, G | P2 | Previews never execute file content |
| ENG-08 | **Layout**: split views, resizable panels, command palette, keyboard navigation | C, G | P2 | Every action in the palette is keyboard-reachable |
| ENG-09 | **Workspace search**: fuzzy file finder and content search | C | P2 | Search in a 100,000-file repository answers within budget |

## 6. Repository panel (`FORGE`)

| ID | Feature | Origin | Phase | Done when |
|---|---|---|---|---|
| FORGE-01 | **GitHub, GitLab, Gitea and Forgejo**: issues, pull requests, checks, merges; any issue or PR becomes a task (MA-04) | C | P4 | All four forges pass the same integration suite against recorded fixtures |

## 7. Canvas (`CANVAS`)

| ID | Feature | Origin | Phase | Done when |
|---|---|---|---|---|
| CANVAS-01 | **Infinite board** holding chats, files, terminals and notes | C | P4 | 200 items pan and zoom at 60 fps |

## 8. Browser and computer use (`BRW`)

| ID | Feature | Origin | Phase | Done when |
|---|---|---|---|---|
| BRW-01 | **Agent-controlled browser**: headless Chromium on the server, streamed to the UI; agents open and operate their own tabs; the user watches the cursor and can take over | G | P4 | An agent completes a scripted form flow while the user watches; takeover pauses the agent |
| BRW-02 | **Annotations**: point at page elements and attach notes to the next prompt | G | P4 | The agent receives selector, text and note for every annotation |
| BRW-03 | **Share page and errors** into the conversation | C | P4 | Console errors and a page snapshot attach in one action |
| BRW-04 | **Computer use** (optional): an agent operates a virtual desktop inside the sandbox container, streamed to the UI | C, G | P5 | Off by default; works only inside a sandbox container |

## 9. Capabilities (`CAP`)

| ID | Feature | Origin | Phase | Done when |
|---|---|---|---|---|
| CAP-01 | **Capabilities page** per agent: packages, plugins, extensions, skills, prompts, MCP servers | C, G | P4 | Shows the same inventory as each agent's own CLI |
| CAP-02 | **MCP management**: local scan, add and remove (stdio and HTTP), registry search and install, per-session passthrough to ACP agents | C | P4 | An installed MCP server is callable by an ACP agent in the next session |
| CAP-03 | **Skill packs** per agent: install, adopt, back up | C | P4 | Installing and removing a skill pack leaves no residue |

## 10. Usage (`USE`)

| ID | Feature | Origin | Phase | Done when |
|---|---|---|---|---|
| USE-01 | **Token usage analytics**: trends, cache hit rate, activity heatmap, usage by project, agent, model and session, cost at list prices | C | P4 | Totals match the agents' own usage records on fixtures |

## 11. Voice (`VOICE`)

| ID | Feature | Origin | Phase | Done when |
|---|---|---|---|---|
| VOICE-01 | **Dictation** with OpenAI, Groq, Deepgram or local whisper (whisper-rs) | G | P5 | Local dictation works with no API key |
| VOICE-02 | **Realtime voice companion**: search, discuss work, start a task | G | P5 | A spoken request starts a task in the selected agent |

## 12. Documents and research (`DOC`)

| ID | Feature | Origin | Phase | Done when | Status |
|---|---|---|---|---|---|
| DOC-01 | **Office documents** with live previews; PDF viewer beside the conversation | C | P5 | DOCX, XLSX, PPTX and PDF preview without leaving the app | Documented |
| DOC-02 | **Research skills** usable by any agent | C | P5 | Skills install per agent through CAP-03 | Documented |

## 13. Platform (`PLAT`)

| ID | Feature | Origin | Phase | Done when | Status |
|---|---|---|---|---|---|
| PLAT-01 | **Distribution**: one static binary and one Docker image; configurable bind address; optional TLS; works behind a reverse proxy | C, N | P0 | `docker run` plus a browser gives a working instance in under a minute |  |
| PLAT-02 | **Authentication**: access token with pairing, optional password, HttpOnly session cookies, CSRF protection, rate limits | C, N | P0 | Unauthenticated requests get no data; the security test suite passes |  |
| PLAT-03 | **Web Push notifications** when a turn ends or an agent needs input | N | P3 | Notifications arrive with the tab closed |  |
| PLAT-04 | **CLI** for scripts and CI: prompt an agent, stream replies or JSON events, attach to a running server | C | P4 | `git diff \| dirigent ask -a codex "review this"` works |  |
| PLAT-05 | **Backup and sync**: encrypted backups (age), configuration sync through a file or WebDAV | C | P5 | A restore on a fresh instance reproduces settings, projects and tasks | Documented |
| PLAT-06 | **Settings**: general, appearance, agents, model providers per agent, version control, browser, computer use, collaboration, shortcuts, web service, system, logs | C | P1 to P5 | Every setting is server-side state, never browser-only |  |
| PLAT-07 | **Internationalisation**: English, German, Spanish, French, Portuguese, Japanese, Korean, Simplified and Traditional Chinese, Arabic (RTL) | C | P5 | No hard-coded UI strings; RTL layout passes visual checks |  |
| PLAT-08 | **Theming**: light, dark, system and 12 themes, token-level recolouring, wallpapers, corner radius, chat width, custom CSS, text size, reduced motion | C, G | P5 | Every theme passes contrast checks |  |
| PLAT-09 | **Logs and diagnostics** viewer | C | P2 | Logs are searchable and never contain secrets |  |
| PLAT-10 | **Project boot**: scaffold a new project visually with a live preview | C | P5 | A scaffolded project builds and previews | Documented |
| PLAT-11 | **Updates**: self-update of the server and version pinning of agents | C | P5 | A failed update rolls back automatically | Documented |

## 14. Later and optional (`OPT`)

| ID | Feature | Origin | Phase | Done when |
|---|---|---|---|---|
| OPT-01 | **Chat channels** (Telegram, Discord, Slack, Matrix and others) as plugins | C | after v1 | Defined when planned |

---

## Coverage

Counted from the tables above (a feature can have several origins).

| Area | Features | Exists in Codeg | Exists in GooeyPi | New in Dirigent |
|---|---|---|---|---|
| Agents and drivers | 8 | 5 | 3 | 5 |
| Conversation | 7 | 7 | 4 | 0 |
| Sessions and history | 5 | 4 | 2 | 2 |
| Multi-agent work and orchestration | 8 | 4 | 5 | 2 |
| Engineering loop | 9 | 9 | 5 | 0 |
| Repository panel | 1 | 1 | 0 | 0 |
| Canvas | 1 | 1 | 0 | 0 |
| Browser and computer use | 4 | 2 | 3 | 0 |
| Capabilities | 3 | 3 | 1 | 0 |
| Usage | 1 | 1 | 0 | 0 |
| Voice | 2 | 0 | 2 | 0 |
| Documents and research | 2 | 2 | 0 | 0 |
| Platform | 11 | 10 | 1 | 3 |
| Later and optional | 1 | 1 | 0 | 0 |
| **Total** | **63** | **50** | **26** | **12** |

| Phase | Features starting there |
|---|---|
| P0 | 5 |
| P1 | 16 |
| P2 | 12 |
| P3 | 8 |
| P4 | 11 |
| P5 | 10 |

The full command surface of Codeg is tracked in [parity/codeg-commands.md](parity/codeg-commands.md) and GooeyPi's
feature list in [parity/gooeypi-features.md](parity/gooeypi-features.md). Before v1.0 every entry there is classified as
matching, partial, missing or deliberately dropped.
