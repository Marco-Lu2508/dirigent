# Dirigent roadmap

Each phase ends only when every feature in it is complete: API, UI, tests, user documentation and benchmarks within
budget. Before a phase starts, its plan breaks the features into tasks with acceptance tests and a cost estimate.

## Phases

| Phase | Theme | Features | Exit criteria |
|---|---|---|---|
| **P0** | Foundation | AGT-01, AGT-07 (process), CHAT-01, PLAT-01, PLAT-02 | From a fresh `docker run`, a browser user pairs, starts a session with an ACP agent, sees streamed text, tool cards and a permission prompt, cancels a turn. CI green (fmt, clippy pedantic, tests, WebAssembly build). Benchmark baseline recorded for every P0 budget |
| **P1** | Agents and sessions | AGT-02 to AGT-08, CHAT-02 to CHAT-05, SES-01 to SES-03, MA-01, ENG-01, PLAT-06 (core) | Every catalog agent installs and runs a turn in CI against its fake or a recorded fixture; native Prime and Hermes drivers pass their suites; history from all agents is searchable within budget |
| **P2** | Engineering loop | ENG-02 to ENG-09, CHAT-06, SES-04, SES-05, PLAT-09 | A full edit, diff, merge, commit and terminal workflow works without leaving the browser; editor and diff budgets met |
| **P3** | Orchestration | MA-02 to MA-08, PLAT-03 | Delegation, agent-created sessions, tasks in worktrees with review, automations and the personal agent run unattended through a server restart |
| **P4** | Integrations | FORGE-01, CANVAS-01, BRW-01 to BRW-03, CAP-01 to CAP-03, USE-01, PLAT-04, CHAT-07 | All four forges pass the shared suite; browser control and annotations work end to end; usage totals match fixtures |
| **P5** | Extras and polish | VOICE-01, VOICE-02, DOC-01, DOC-02, BRW-04, PLAT-05, PLAT-07, PLAT-08, PLAT-10, PLAT-11 | All ten languages and twelve themes ship; backup restores on a fresh instance; voice works with a local model |
| **v1.0** | Parity and performance | all of the above | Every entry in `docs/parity/` is classified as matching, partial with an issue, or deliberately dropped; every performance budget is met on the reference machine |

OPT-01 (chat channels) is planned after v1.0.

## How work flows

Each task moves through four roles. Generation and verification are kept apart, because an agent that wrote code is
a biased judge of it.

1. **Planner** writes the task spec: the feature ID, the observable behaviour, the acceptance tests, the files and
   crates involved, and what is out of scope.
2. **Implementer** builds the task on its own branch and worktree, with tests, and opens a pull request.
3. **Reviewer** reads the pull request adversarially, using a different model and a fresh context from the
   implementer, and looks for reasons it is wrong: missed acceptance criteria, unsafe error handling, layering
   violations, missing tests, performance traps.
4. **Verifier** runs the full check suite in a clean environment and the task's acceptance tests.

A failed review or verification sends the task back to the implementer with the findings. A task merges only when both
pass. Bigger behaviour changes get a short design note in the pull request first.

## Models

| Role | Default | Escalation |
|---|---|---|
| Planner and reviewer | a frontier model (currently Claude Opus 5.5) | none |
| Implementer | a fast, low-cost model (currently Claude Haiku 5.5) for well-scoped tasks | Claude Sonnet 5.5 for protocol, concurrency, parser and UI-framework core tasks, or after two failed review rounds |
| Verifier | deterministic tooling (`just ci`, acceptance tests); a model only summarises failures | none |

Model choices are revisited at each phase plan against review failure rates and cost per merged task.
