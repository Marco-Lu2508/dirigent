# Phase 1 plan: history and search

> **Contract names:** [P1-contracts.md](P1-contracts.md) (with [part 2](P1-contracts-2.md)) is authoritative for every shared type, variant, field, route, error code and migration number; where this plan differs, the contract wins.

Features: SES-02 (cross-agent history aggregation) and SES-03 (full-text search), plus the history half of AGT-05
(a Hermes session started elsewhere appears in history) and the "grouped by project" part of SES-01 for history
sessions. See [../FEATURES.md](../FEATURES.md).

Exit criterion (roadmap, P1): history from every agent is readable through Dirigent's transcript model, each source
passes fixture tests, and 100,000 indexed sessions answer a search within 50 ms p95 on the reference machine.

This plan spans four files: this one (task graph, rules, crate and search design, proposed contract changes, open
questions), [P1-history-tasks.md](P1-history-tasks.md) (index, service, integration, UI and benchmark: H20 to H24),
[P1-history-parsers.md](P1-history-parsers.md) (mapping rules, parser rules, JSON and JSONL stores: H2 to H14) and
[P1-history-parsers-db.md](P1-history-parsers-db.md) (shared readers, SQLite and binary stores: H1, H15 to H18).

**Status:** H0 is done (branch `design/P1-A1-history`): the crate `crates/dirigent-history` with the public API of
section 1 and the Claude Code reference source with synthetic fixtures and 15 acceptance tests. Every parser task
copies its shape.

## Task graph

| Task | Title | Crates | Depends on | Wave | Size | Model |
|---|---|---|---|---|---|---|
| H0 | Crate seed, registry, Claude Code reference source | `dirigent-history` | none | 0 (done) | L | Opus |
| H1 | Shared readers: read-only SQLite, protobuf wire format | `dirigent-history` | H0 | 1 | S | Haiku |
| H2 | Codex | `dirigent-history` | H0 | 1 | L | Haiku |
| H3 | Gemini CLI | `dirigent-history` | H0 | 1 | M | Haiku |
| H4 | Pi family core and pi | `dirigent-history` | H0 | 1 | M | Haiku |
| H7 | Kiro | `dirigent-history` | H0 | 1 | M | Haiku |
| H8 | Grok | `dirigent-history` | H0 | 1 | M | Haiku |
| H9 | Cline | `dirigent-history` | H0 | 1 | M | Haiku |
| H10 | CodeBuddy | `dirigent-history` | H0 | 1 | M | Haiku |
| H11 | Kimi Code | `dirigent-history` | H0 | 1 | M | Haiku |
| H12 | OpenClaw | `dirigent-history` | H0 | 1 | S | Haiku |
| H13 | Qoder | `dirigent-history` | H0 | 1 | M | Haiku |
| H14 | DeepSeek | `dirigent-history` | H0 | 1 | M | Haiku |
| H20 | Catalog and tantivy index | `dirigent-history` | H0 | 1 | L | Sonnet |
| H5 | oh-my-pi | `dirigent-history` | H4 | 2 | S | Haiku |
| H6 | Prime Agent | `dirigent-history` | H4 | 2 | S | Haiku |
| H15 | OpenCode | `dirigent-history` | H1 | 2 | L | Haiku |
| H16 | Hermes Agent | `dirigent-history` | H1 | 2 | M | Haiku |
| H17 | Cursor | `dirigent-history` | H1 | 2 | L | Haiku |
| H18 | Antigravity | `dirigent-history` | H1 | 2 | L | Haiku |
| H21 | History service: worker thread, watcher, refresh | `dirigent-history` | H20 | 2 | M | Sonnet |
| H22 | Server and protocol integration | `dirigent-server`, `dirigent-protocol`, `dirigent-types` | H21, section 3 approved, P1-A5 resume and global events | 3 | M | Sonnet |
| H24 | Search benchmark | `dirigent-bench` | H21 | 3 | S | Haiku |
| H23 | History UI | `dirigent-ui` | H22 | 4 | M | Haiku |

Sizes: S up to about 300 changed lines including tests and fixtures, M up to 700, L up to 1,200. Agents without a
readable native store (ZCode, Trae, Command Code, MiniMax Code, custom ACP agents) get their history from Dirigent's
own transcripts; that is part of H22, not a parser task. AGT-02 lists 22 agents: 18 have a source here and the
remaining four are covered by H22.

## Rules for every task

- [../../AGENTS.md](../../AGENTS.md) and the rules of [P0.md](P0.md#rules-for-every-task) apply: own worktree, only
  the crates the task names, `source /opt/data/projects/dirigent-env.sh &&` before every cargo or just command,
  `just fmt-check`, `just clippy` and `just test` green, dependencies only through `[workspace.dependencies]` with a
  one-line reason, Conventional Commit naming the task (`feat(history): Codex source (P1-H2)`), no push, no merge.
- Files stay under about 350 lines; split by responsibility (see `sources/claude/`: `mod.rs` for the store layout,
  `builder.rs` and `assistant.rs` for the record fold, `records.rs` for record classification, `tools.rs` for tool
  names).
- `dirigent-types`, `dirigent-protocol` and the `AgentDriver` interface stay unchanged until section 3 is approved;
  the public items of `dirigent-history` that H0 created change only with a note in the commit message.

Parser tasks also follow the [parser rules and common acceptance tests C1 to C8](P1-history-parsers.md#rules-for-every-parser-task).

## 1. The `dirigent-history` crate

### 1.1 Layout

```
crates/dirigent-history/src/
  lib.rs, error.rs  crate guarantees and re-exports; HistoryError (thiserror)
  env.rs        SourceEnv: home directory plus environment variables, injected (tests never read the process's)
  meta.rs       SessionKey, SessionMeta, SourceLocation, SourceStamp, TokenUsage
  source.rs     HistorySource trait, ScanEntry, LoadedSession
  registry.rs   SourceRegistry, KnownStamps, ScanDiff: incremental discovery
  scan.rs, jsonl.rs  bounded directory walk and file stamps; tolerant JSON Lines reader (bad lines counted)
  text.rs, timestamp.rs  titles, truncation, injected-tag removal; RFC 3339 and epoch values to milliseconds
  sources/      one module per agent; claude/ is the reference
  (H1) sqlite.rs, proto.rs   (H20) catalog.rs, index/   (H21) service.rs, service/
```

Dependencies: `dirigent-types`, `serde`, `serde_json`, `thiserror`, `time` (feature `parsing`, added by H0). H1 adds
`rusqlite` (already in the workspace), H14 `zstd`, H20 `tantivy = "0.27"`, H21 `notify = "9"` and
`notify-debouncer-full = "0.8"`. The crate depends on no other Dirigent crate but `dirigent-types` (layering table in
the architecture document).

### 1.2 Types (in `meta.rs`, already implemented)

- `SessionKey { agent_id: AgentId, native_id: String }`, displayed and parsed as `agent_id:native_id` (agent ids
  never contain `:`). The native id is what the agent's own resume command accepts.
- `SessionMeta`: `key`, `title`, `cwd`, `git_branch`, `models` (distinct, first-use order; `model()` is the last),
  `created_at_ms`, `updated_at_ms` (non-optional, falling back to the file's mtime), `message_count` (user plus agent
  messages), `usage: TokenUsage`, `parent: Option<SessionKey>` (sub-agent sessions), `location`, `stamp`. The project a
  session belongs to is derived from `cwd` by the catalog (section 2.1), not parsed.
- `SourceLocation { path, entry: Option<String> }`: a whole file, or one record of a shared file (a database row).
- `SourceStamp { len, modified_ms }`: size and mtime for files; message count and newest change time for records.
- `TokenUsage { input_tokens, output_tokens, cache_read_tokens, cache_write_tokens }`; reasoning counts as output.

### 1.3 The `HistorySource` trait (in `source.rs`, already implemented)

```rust
pub trait HistorySource: Send + Sync {
    fn agent_id(&self) -> &AgentId;
    /// Bump when a fix changes what is read from unchanged files; catalogs then re-read the agent's sessions.
    fn format_version(&self) -> u32 { 1 }
    /// Directories or files to watch; listed even when they do not exist yet.
    fn watch_roots(&self) -> Vec<PathBuf>;
    /// Every session location with its stamp: a directory walk with stat calls, or one query. Never a parse.
    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError>;
    /// A changed path below a watch root to its session; None means "rescan the store".
    fn locate(&self, changed: &Path) -> Option<SourceLocation> { None }
    /// Summary only. Ok(None) when the location holds no conversation. Default: load and drop the transcript.
    fn read_meta(&self, entry: &ScanEntry) -> Result<Option<SessionMeta>, HistoryError>;
    /// Summary and transcript in one pass.
    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError>;
}
pub struct LoadedSession { pub meta: SessionMeta, pub transcript: Transcript, pub skipped_lines: u32 }
```

Every method blocks and must run off the async runtime. A source is read-only (never writes, locks or migrates an
agent's files, opens databases read-only), never panics (parser rule 4), streams files instead of reading them whole,
and resolves directories only through `SourceEnv`. `load` rejects locations outside its store with `NotFound`, so a
location coming back from a client can never point the reader elsewhere.

### 1.4 Mapping into the transcript model

Sources produce the same `Transcript` a live session has, by folding `SessionEventKind`s with `Transcript::apply`;
the full mapping table (prompts, replies, thoughts, tool calls and results, plans, interrupts, errors, compactions,
titles, times, usage) is in [P1-history-parsers.md](P1-history-parsers.md#mapping-into-the-transcript-model),
next to the parser rules that use it.

### 1.5 Registry and incremental discovery (in `registry.rs`, already implemented)

`SourceRegistry` holds one `Arc<dyn HistorySource>` per agent (`register` rejects duplicates,
`with_builtin_sources(&SourceEnv)` registers every built-in source). The caller keeps `KnownStamps`, the stamp of
every location it has seen, including empty and unreadable ones, and asks what changed:

- `refresh(agent, &known) -> ScanDiff`: one `scan`, then `read_meta` only for locations whose stamp differs.
  `ScanDiff { changed: Vec<SessionMeta>, removed: Vec<SourceLocation>, empty: Vec<ScanEntry>, failed: Vec<(ScanEntry,
  String)>, unchanged: usize }`; `new_stamps()` yields what to remember. A failing location never fails the scan.
- `refresh_paths(agent, &changed_paths, &known)`: for file-change notifications; `stat`s only the sessions that
  `locate` maps the paths to, and falls back to `refresh` when a path does not map to a single-file session.
- `refresh_all(&known_by_agent, threads)`: every source on a bounded set of scoped threads.
- `load(agent, &location)` and `agents_watching(path)`.

Restart cost with nothing changed: one directory walk and one `stat` per session file, no parse.

### 1.6 Concurrency

- `dirigent-history` has no async code. H21's `HistoryService` owns one worker thread (`dirigent-history`) that
  performs every write: refreshes, transcript loads for indexing, catalog updates and index commits, so writes never
  contend. It receives work over a channel: file-change batches from the watcher, refresh requests, Dirigent's own
  transcripts (H22), a periodic full rescan every 10 minutes as a safety net for missed notifications.
- Reads (list, search, load one transcript) run on the caller's thread: the server calls them through
  `spawn_blocking`. The tantivy `Searcher` and a read-only catalog connection per call make them independent of the
  worker.
- For the initial index of a large history the worker loads changed sessions on up to four scoped threads and
  commits every 500 sessions or two seconds, so results appear early and progress can be reported.
- The tantivy `IndexWriter` (with its memory arena) exists only while there is work and is dropped after the commit,
  so an idle server keeps its idle memory budget.

## 2. Search design (SES-03)

### 2.1 Catalog

A SQLite file `index/history.sqlite3` in the data directory (`DIRIGENT_DATA_DIR`; the `index/` of ARCHITECTURE.md
section 4), owned by `dirigent-history` (WAL, `prepare_cached`, migrations like the store's). It is derived data:
deleting `index/` loses nothing but triggers a full rescan. Tables:

- `history_session`: one row per session: every `SessionMeta` field (models as a JSON array, usage as four columns,
  location as two), the derived `project` (the nearest ancestor of `cwd` that contains `.git`, looked up once per
  distinct `cwd` and cached in a table; `cwd` itself when there is none), `indexed_len` and `indexed_modified_ms`
  (the stamp the tantivy index holds; NULL means "index me"), and `dirigent_session` (H22). Indexes on
  `(updated_at_ms DESC)`, `(agent_id, updated_at_ms DESC)`, `(project, updated_at_ms DESC)` and a unique one on the
  location.
- `history_stamp`: every location seen with its stamp and state `session`, `empty` or `failed` (with the error), so
  `KnownStamps` is one query per agent at start-up.
- `history_source`: per agent the `format_version` last used; a mismatch drops that agent's stamps (full re-read).
- `history_meta`: schema version and the tantivy schema version.

Listing without a query (`list(filter, cursor, limit)`) is a catalog query ordered by `updated_at_ms DESC` with a
keyset cursor `(updated_at_ms, key)` and pages of at most 500 rows.

### 2.2 Index schema (tantivy 0.27, `index/tantivy/` in the data directory)

One document per **turn** (a user prompt and everything up to the next prompt) plus one per session title. Turns keep
the document count near 10 per session (a probe with 1.1 million documents is in 2.6), give hits a place to jump to,
and keep stored texts small, which keeps snippets cheap.

| Field | Options | Content |
|---|---|---|
| `key` | `STRING \| STORED` | `agent_id:native_id`; `delete_term` on it replaces a whole session |
| `session` | `u64`, `INDEXED \| FAST` | FNV-1a 64 of `key`; collapses hits per session through the fast field |
| `agent` | `STRING` | agent id (filter) |
| `project` | `STRING`, multi-valued | the project and every ancestor directory of `cwd` (prefix filter as an exact term) |
| `model` | `STRING`, multi-valued | every model of the session |
| `updated_ms` | `i64`, `INDEXED \| FAST \| STORED` | session's last activity (date filter, recency tie-break) |
| `item` | `u64`, `STORED` | index of the turn's first transcript item; `u64::MAX` for the title document |
| `title` | `TEXT \| STORED` | title document only, boosted 2x |
| `text` | `TEXT \| STORED` | the turn: user text, agent text, tool titles and file paths; thoughts and tool output are not indexed; at most 32 KiB |

The schema version lives in the catalog; a different version recreates the index directory and marks every session
"index me".

### 2.3 Incremental indexing

1. The watcher (`notify-debouncer-full`, 500 ms) reports changed paths; `agents_watching` maps them to sources.
2. The worker calls `refresh_paths`, or `refresh` for stores that do not map paths (databases), with the agent's
   `KnownStamps` from the catalog.
3. For each changed session: `load`, then catalog upsert and `delete_term(key)` plus the new turn documents in the
   open `IndexWriter`. Removed locations delete both. Empty and failed ones only record their stamp.
4. Commit when the batch is done, or every 500 sessions or two seconds while it runs; then `reader.reload()`, bump the
   history revision and notify subscribers (H22 turns that into a WebSocket hint).
5. A session that changes again while indexing (a live agent appending) is picked up by the next batch; a session
   being written is re-read at most once per debounce window.

If the watcher cannot watch a root (missing directory, inotify limit), the source is rescanned every 60 seconds and
the status reports it as polled; a root that appears later is picked up by the next rescan.

### 2.4 Queries, filters and snippets

- Text goes through `QueryParser::for_index(&index, [title, text])` with `set_conjunction_by_default()` and a title
  boost of 2, using `parse_query_lenient` (a stray quote never fails a search). Before parsing, a trailing `*` on a
  term shorter than three characters is removed and leading wildcards are rejected, since prefix expansion is the
  expensive case (2.6).
- Filters are `Must` clauses of a `BooleanQuery`: `TermQuery` on `agent` (several agents as a `Should` group), on
  `project`, on `model`, and a `RangeQuery` on `updated_ms` (`Bound<Term>` from `Term::from_field_i64`).
- Collection: `TopDocs::with_limit(200).order_by_score()` (in 0.27 `with_limit` alone is not a collector), then
  collapse by the `session` fast field keeping the first hit per session, until `limit` sessions (at most 100). When
  fewer sessions than asked come back from 200 hits, search again with 1,000.
- Snippets: `SnippetGenerator::create(&searcher, &query, field)` for `text` and `title`, `set_max_num_chars(160)`;
  a hit returns the snippet's `fragment()` and `highlighted()` byte ranges, never HTML, so the UI renders it as text
  with marked ranges.
- Hits are joined with the catalog (`SELECT … WHERE key IN (…)`) for title, agent, project, time and counts.

### 2.5 Dirigent's own sessions

Sessions Dirigent drove are history too: H22 feeds their transcript (from `dirigent-store`) to the service after
each turn and on close, keyed `(agent id, the agent's own session id)` when the driver reports it (ACP `sessionId`,
stored as P1-A5's `agent_session_id`, see 3.1), else `(agent id, "dirigent-" + session id)`, and with the catalog
column `dirigent_session` set. When the agent also keeps its own record (Claude Code under claude-agent-acp writes the
JSONL whose file name is that same session id), both have the same key: the record from the agent's store wins
(richer, with usage), the link to the Dirigent session is kept, and the session is listed once. A Dirigent-fed record
never replaces one read from the agent's store.

### 2.6 Budget and measurements

Budget: 100,000 sessions, search p95 under 50 ms end to end (parse, collect, collapse, snippets, catalog join) on the
4-core reference machine; H24 measures it. A probe of this design (tantivy 0.27, release build, 100,000 synthetic
sessions with a title document and ten turns of 40 to 99 words each: 1.1 million documents, 490 MB, indexed in
86 s by one writer with a 256 MB arena) on a 14-thread host that was compiling for other agents at the same time
measured:

- per query type, the median of ten runs: 0.1 to 4 ms for one to three words with or without agent and date
  filters, 1 to 3 ms for a prefix, 10 ms for a phrase of the two most frequent words; collapsing and both snippet
  generators added under 1.2 ms;
- over 200 mixed queries, p50 4.9 ms but p95 94 ms. The slow runs (40 to 70 ms) hit cheap queries as often as
  expensive ones, also in a second pass over the same queries, which points at the shared host (page-cache pressure
  and CPU contention from the parallel compiles) rather than at query cost; this probe cannot separate the two;
- re-indexing one session with its own commit: 206 ms, which is why commits are batched.

So the median cost is a tenth of the budget, and the tail has to be measured on an idle machine: H24 runs on the
reference machine, warms up with one pass over the query list and reports that cold pass separately. Real turns are
longer than the probe's, so H24's corpus uses 150 to 400 words per turn and its numbers are the binding ones. If the
warm p95 exceeds 50 ms there, the levers in order are: merge segments after the initial index, cap indexed turn text
at 8 KiB instead of 32 KiB, drop the most frequent 50 tokens from phrase queries, and collect 100 instead of 200 hits
before collapsing.

## 3. PROPOSED CONTRACT CHANGES (for the reviewer; not implemented)

Nothing in this section is in the code yet. `dirigent-types` and `dirigent-protocol` are shared contracts; per
[P1-decisions.md](P1-decisions.md) this section is merged with the other P1 plans' proposals into one contract
change before H22 starts. It reuses what the conversation plan (P1-A5,
[P1-conversation-contract.md](P1-conversation-contract.md)) already proposes instead of adding parallel fields.

### 3.1 `dirigent-types`: new module `history`

```rust
/// Moved from dirigent-history (which then re-exports it), so the UI can show usage.
pub struct TokenUsage { pub input_tokens: u64, pub output_tokens: u64, pub cache_read_tokens: u64, pub cache_write_tokens: u64 }

/// A session from any agent's history, as lists and search results show it.
pub struct HistorySession {
    pub key: String, pub agent_id: AgentId, pub native_id: String, // key is "agent_id:native_id"
    pub title: Option<String>, pub cwd: Option<String>, pub project: Option<String>, pub git_branch: Option<String>,
    pub models: Vec<String>, pub created_at_ms: i64, pub updated_at_ms: i64, pub message_count: u32,
    pub usage: TokenUsage,
    pub parent_key: Option<String>,          // the session that started this sub-agent session
    pub dirigent_session: Option<SessionId>, // set when Dirigent drove it
}
pub struct HistoryFilter {             // every field optional; empty lists mean "any"
    pub agents: Vec<AgentId>, pub project: Option<String>, pub models: Vec<String>,
    pub updated_from_ms: Option<i64>, pub updated_to_ms: Option<i64>,
}
pub struct HistorySnippet { pub text: String, pub highlights: Vec<[u32; 2]> } // byte ranges into text, never HTML
pub struct HistoryHit { pub session: HistorySession, pub item_index: Option<u32>, pub snippet: Option<HistorySnippet> }
pub struct HistorySourceStatus {
    pub agent_id: AgentId, pub roots: Vec<String>, pub sessions: u32, pub failed: u32,
    pub watching: bool,                 // false: polled every 60 s
    pub last_scan_ms: Option<i64>,
}
```

No new field on `SessionInfo`: the link in 2.5 uses P1-A5's `agent_session_id` (store column
`sessions.agent_session_id`, `SessionHandle::agent_session_id`), the agent's own id for a session Dirigent drives.

### 3.2 `dirigent-protocol`

| Route | Body | Response |
|---|---|---|
| `HISTORY_LIST = "/api/v1/history/list"` | `HistoryListRequest { filter, cursor: Option<String>, limit: Option<u32> }` (limit 1 to 500, default 200) | `HistoryListResponse { sessions: Vec<HistorySession>, next_cursor: Option<String> }`, newest first |
| `HISTORY_SEARCH = "/api/v1/history/search"` | `HistorySearchRequest { query: String, filter, limit: Option<u32> }` (1 to 100, default 50; query at most 512 bytes) | `HistorySearchResponse { hits: Vec<HistoryHit>, took_ms: u32 }` |
| `HISTORY_TRANSCRIPT = "/api/v1/history/transcript"` | `HistoryRef { key: String }` | `HistoryTranscriptResponse { session, items: Vec<TranscriptItem>, skipped_lines: u32 }`; unknown key 404 |
| `HISTORY_STATUS = "/api/v1/history/status"` | `{}` | `HistoryStatusResponse { revision: u64, progress: Option<HistoryProgress { done: u32, total: u32 }>, sources: Vec<HistorySourceStatus> }` |
| `HISTORY_REFRESH = "/api/v1/history/refresh"` | `HistoryRefreshRequest { agent_id: Option<AgentId> }` | `Ack`; queues a rescan |
| `HISTORY_OPEN = "/api/v1/history/open"` | `HistoryRef { key }` | `SessionInfo` of a new Dirigent session for that agent and cwd with `agent_session_id` = the native id and the history transcript as its starting transcript; P1-A5's lazy resume (CV-25) resumes it on the first message |

WebSocket: `GlobalEvent::HistoryChanged { revision: u64 }` on P1-A5's `ServerMessage::Global` channel, coalesced
to at most one per second; a client refetches what it shows when the revision grows, and after a reconnect reads it
from `HISTORY_STATUS`. If the reviewer prefers the snapshot semantics of the catalog plan's `ServerMessage::Catalog`,
a `ServerMessage::History { revision }` behaves the same.

### 3.3 Server (not a shared contract; listed so the reviewer sees the whole change)

- `AppState::history: Arc<HistoryService>`; `ServerConfig::history_enabled` (default true, `DIRIGENT_HISTORY=0`
  disables) and `history_dir = data_dir/index`. The service starts on its own thread after the listener binds, so the
  cold-start budget is unaffected; the history routes answer from the catalog while the first scan runs.
- `HistoryChanged` goes out through P1-A5's global event publisher; the service's change callback feeds it.
- The session forwarding task hands each finished turn and each close to `HistoryService::upsert_dirigent` (2.5).
- Docker and README: agent homes are mounted read-only (`-v ~/.claude:/home/dirigent/.claude:ro`, one line per
  agent); the server reads them through `SourceEnv::from_process()`.

### 3.4 UI

A History view next to the session list: a virtualised list grouped by project with filter chips (agent, project,
model, date range), a search box (debounced 150 ms) whose results show agent, title, project, relative time, model,
message count and the snippet with its highlighted ranges; opening an entry shows its transcript read-only with the
same item components as live sessions, scrolled to the hit's item, with "Open live session" when
`dirigent_session` is set. A status line shows indexing progress and per-source problems ("Codex: 2 files could not
be read").

## 4. Open questions for the reviewer

1. **Agent ids.** The sources use the catalog ids of P1-A4 (`docs/plans/data/p1-catalog-builtin.jsonl` on `main`):
   `claude-code`, `codex`, `gemini-cli`, `pi`, `oh-my-pi`, `prime-agent`, `kiro`, `grok`, `cline`, `codebuddy`,
   `kimi-code`, `openclaw`, `qoder`, `deepseek`, `opencode`, `hermes`, `cursor`, `antigravity`. Confirm that a
   history source's id must always equal its catalog id (the link in 2.5 relies on it).
2. **Catalog placement.** The catalog is a SQLite file of `dirigent-history` (derived data under `index/`) rather
   than tables in `dirigent-store`, which keeps the store free of history types and the layering intact. Accept, or
   move it into the store with a row type of its own?
3. **Ownership overlaps.** The Hermes (P1-A3) and Prime (P1-A2) plans may claim their history readers. H16 and H6 are
   specified here so nothing is missing; drop them if those plans own the readers, keeping the source interface.
4. **Opening history in Dirigent.** `HISTORY_OPEN` (3.2) depends on P1-A5's resume (CV-25) and on the agent
   supporting `session/resume` or `session/load`; without them the opened session starts fresh with the old
   transcript as context. Accept, or keep history read-only in P1?
5. **CJK text.** The default tokenizer splits on non-alphanumeric characters, so Chinese, Japanese and Korean text
   is indexed as whole runs and matches poorly. A bigram tokenizer for CJK runs is a
   follow-up unless the reviewer wants it in H20.
6. **Prime's layout.** The brief for this plan names `~/.prime/agent/sessions/<encoded-cwd>/<timestamp>_<uuid>.jsonl`
   (pi's layout); the current Prime source writes flat `sessions/<uuidv7>.jsonl` (`pa-core/src/session/manager/ids.rs`).
   H6 reads both; confirm which versions matter.
7. **Fixture rule.** SES-02's "done when" (FEATURES.md) and the parser fixture line of ARCHITECTURE.md section 9 ask
   for fixtures from "real, anonymised session files"; this plan forbids committing real sessions in any form and
   uses hand-written fixtures checked against the formats. Proposed wording for both: "fixture tests written from
   the agent's format (synthetic data only)". Neither file is changed on this branch.
