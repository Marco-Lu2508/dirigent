# GooeyPi feature list (parity checklist)

Taken from the GooeyPi README at v1.1.21 (2026-10-25), <https://github.com/am-will/gooey-pi>. Each line maps to the
Dirigent feature that covers it. Status is filled in during the parity audit: `matching`, `partial`, `missing` or
`dropped (out of scope)`.

| GooeyPi capability | Dirigent | Status |
|---|---|---|
| One workspace for Pi, oh-my-pi and Prime Agent; harness switcher; executable detection and custom path | AGT-02, AGT-04, AGT-06 | |
| Each harness keeps its own projects, sessions, models, provider visibility and running work | AGT-08, SES-01 | |
| Streaming conversation with Markdown, reasoning summaries, tool activity, retries, compaction | CHAT-01, CHAT-05 | |
| Model, reasoning level and Fast mode selection | AGT-08 | |
| Queue a follow-up or steer a running agent; swappable shortcuts | CHAT-02 | |
| Images (PNG, JPEG, GIF, WebP) in prompts for vision models | CHAT-04 | |
| Resume, rename, search, archive, restore sessions | SES-01, SES-03 | |
| OMP child-agent history in an inspector next to the parent | AGT-06 | |
| Activity view of running, finished, failed and waiting work | MA-01 | |
| Projects with grouped sessions; search of projects, chats and branches | ENG-01, SES-03 | |
| Switch linked git worktrees from the composer; create a branch worktree as a new workspace | ENG-02 | |
| Saved project setup and run scripts in the integrated terminal | ENG-01 | |
| `@session` mentions, copy session UUID, agents create and message sessions | SES-04, MA-03 | |
| Git status, diffs, stage, unstage, restore with confirmation, commit | ENG-02, ENG-03 | |
| File browser, reveal files | ENG-07 | |
| Multiple terminal tabs; highlight output to attach it to the next prompt | ENG-06 | |
| Right-hand Summary, Changes, Browser and Files panels | ENG-08 | |
| Isolated in-app browser with address bar, history, downloads, external handoff | BRW-01 | |
| Point at page elements and add notes attached to the next message | BRW-02 | |
| Agent browser control with visible cursor and user takeover | BRW-01 | |
| One-time and recurring schedules with project, session, model, reasoning, timezone; run now, pause, resume, history | MA-05 | |
| Prime heartbeats next to schedules | MA-07 | |
| Background mode from the macOS menu bar, launch at login | dropped (server runs continuously) | |
| Capabilities page: packages, plugins, extensions, skills, prompts, MCP servers | CAP-01, CAP-02 | |
| Ask-User dialog capability | MA-08 | |
| TryCUA computer control (optional) | BRW-04 | |
| Dictation with OpenAI, Groq, Deepgram or local whisper.cpp | VOICE-01 | |
| Realtime voice companion that can start a task | VOICE-02 | |
| Animated desktop pet | dropped (out of scope) | |
| Light, dark and system theme; text size; reduced motion | PLAT-08 | |
| English, Japanese and Simplified Chinese with regional dates | PLAT-07 | |
| Resizable panels, overlays in narrow windows, keyboard navigation, command palette | ENG-08 | |
| Voice keys encrypted in secure storage; credentials stay with each harness | AGT-08, ARCHITECTURE §6 | |
