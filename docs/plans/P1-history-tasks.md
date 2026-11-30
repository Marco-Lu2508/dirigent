# Phase 1 plan: history index, service, integration, UI and benchmark tasks

Part of the [history plan](P1-history.md); sections referenced as "2.4" and so on are that file's. H20 and H21 are
library work inside `dirigent-history` and need no contract change; H22 and H23 start only after the reviewer has
approved section 3.

## H0 Crate seed and Claude Code reference source (done)

Implemented on `design/P1-A1-history`: sections 1.1 to 1.5 of the plan, `sources/claude/` (a port of Codeg's
`claude.rs` with the follow-ups listed in its module doc), synthetic fixtures in `tests/fixtures/claude/projects/`
and these acceptance tests, which are the templates for C1 to C8:

| Test | Checks |
|---|---|
| `h0_1` | `scan` lists the four session files, not the sub-agent transcript or `notes.txt`; stamps match (C1) |
| `h0_2` | every `SessionMeta` field of the basic session; usage counted once per API response (C2) |
| `h0_3` | the basic session's transcript, item for item; `read_meta` and `load` agree (C3, C7) |
| `h0_4` | the edge file: slash command, injected tags, plan, failed tool, interrupt, API error, compaction, queued prompt, unknown records and blocks, a duplicated record, an invalid and a truncated line (C4) |
| `h0_5` | fallbacks: cwd from the directory name, times from the mtime |
| `h0_6` | a file without conversation is empty, not an error |
| `h0_7` | locations outside the store, including sub-agent files, are `NotFound` |
| `h0_8` | `CLAUDE_CONFIG_DIR` and the home default; no home means no roots (C6) |
| `h0_9` | every 13th byte prefix of both conversation fixtures loads (C5) |
| `h0_10` | pseudo-random bytes and wrongly typed fields load without panicking |
| `h0_11` | `locate` maps session and sub-agent paths to the session, other paths to `None` |
| `h0_12` | `refresh` reads only changed files, reports appended, removed and empty ones |
| `h0_13` | `refresh_paths` stats only the named sessions and falls back to a full refresh |
| `h0_14` | duplicate and unknown agents are errors; `agents_watching` |
| `h0_15` | `with_builtin_sources` through `CLAUDE_CONFIG_DIR`; `refresh_all` on four threads (C8) |

## H20 Catalog and tantivy index (size L, Sonnet)

**Files:** `src/catalog.rs` and `src/catalog/` (schema, queries), `src/index/{mod,schema,chunks,writer,search}.rs`,
`src/project.rs`. **Dependencies:** `tantivy = "0.27"` (full-text index, section 2), `rusqlite` (workspace).

```rust
pub struct HistoryCatalog { /* path; one connection per call, WAL */ }
impl HistoryCatalog {
    pub fn open(path: &Path) -> Result<Self, HistoryError>;        // creates or migrates; a newer schema is recreated
    pub fn known_stamps(&self, agent: &AgentId) -> Result<KnownStamps, HistoryError>;
    pub fn check_format_version(&self, agent: &AgentId, version: u32) -> Result<bool, HistoryError>; // false: stamps dropped
    pub fn apply(&self, agent: &AgentId, diff: &ScanDiff) -> Result<(), HistoryError>; // one transaction
    pub fn pending_index(&self, limit: usize) -> Result<Vec<CatalogEntry>, HistoryError>;
    pub fn mark_indexed(&self, key: &SessionKey, stamp: SourceStamp) -> Result<(), HistoryError>;
    pub fn list(&self, filter: &SearchFilter, after: Option<&ListCursor>, limit: usize)
        -> Result<(Vec<CatalogEntry>, Option<ListCursor>), HistoryError>;
    pub fn get_many(&self, keys: &[SessionKey]) -> Result<Vec<CatalogEntry>, HistoryError>;
    pub fn revision(&self) -> Result<u64, HistoryError>;           // grows with every apply
}
pub struct CatalogEntry { pub meta: SessionMeta, pub project: Option<String>, pub dirigent_session: Option<String> }

pub struct HistoryIndex { /* Index, IndexReader, fields */ }
impl HistoryIndex {
    pub fn open(dir: &Path) -> Result<Self, HistoryError>;         // recreates on a schema version mismatch
    pub fn in_memory() -> Result<Self, HistoryError>;
    pub fn batch(&self) -> Result<IndexBatch<'_>, HistoryError>;   // owns the IndexWriter (50 MB arena) until commit
    pub fn search(&self, query: &SearchQuery) -> Result<Vec<IndexHit>, HistoryError>;
}
impl IndexBatch<'_> {
    pub fn put_session(&mut self, entry: &CatalogEntry, transcript: &Transcript) -> Result<(), HistoryError>;
    pub fn remove_session(&mut self, key: &SessionKey) -> Result<(), HistoryError>;
    pub fn commit(self) -> Result<(), HistoryError>;               // commit, then reload the reader
}
pub fn turn_chunks(transcript: &Transcript) -> Vec<TurnChunk>;   // pure: section 2.2's turn documents
pub struct TurnChunk { pub item_index: u32, pub text: String }
pub struct SearchQuery { pub text: String, pub filter: SearchFilter, pub limit: usize }
pub struct SearchFilter { pub agents: Vec<AgentId>, pub project: Option<String>, pub models: Vec<String>,
                          pub updated_from_ms: Option<i64>, pub updated_to_ms: Option<i64> }
pub struct IndexHit { pub key: SessionKey, pub item_index: Option<u32>, pub snippet: Option<Snippet>, pub score: f32 }
pub struct Snippet { pub text: String, pub highlights: Vec<std::ops::Range<usize>> }
pub fn project_root(cwd: &Path) -> PathBuf;                       // nearest ancestor with `.git`, else cwd
```

**Acceptance tests:**

1. `turn_chunks` of H0's basic fixture yields two chunks at items 0 and 5 whose texts are asserted exactly; tool
   output and thoughts are absent; a chunk over 32 KiB is cut on a character boundary.
2. The catalog applied with the registry's first diff over the Claude fixtures lists three sessions newest first
   with every field; `known_stamps` returns four (the empty file included); reopening keeps both.
3. A changed `format_version` drops the agent's stamps, so the next refresh re-reads every session.
4. `list` pages with a keyset cursor: 450 generated sessions in pages of 200 return each session exactly once while
   new sessions are inserted between pages.
5. After indexing the fixtures, `README` finds the basic session at item 0 with a highlight covering `README` in the
   snippet text; `screenshot` finds the edge session; the agent filter `codex` finds nothing.
6. Project, model and date range filters each include and exclude a matching and a non-matching session.
7. Putting a session again with a new transcript removes its old documents: the old words no longer match it.
8. `remove_session` removes every document of the session; other sessions stay searchable.
9. A session with five matching turns appears once, with its best turn's item index.
10. Queries `"unclosed`, `AND`, `***`, `title:`, a 512-byte string and the empty string return without error (the
    empty one returns no hits).
11. `rea*` matches `README`; `r*` is searched as `r`; `*me` matches nothing and is not an error.
12. Highlight ranges lie on character boundaries of the snippet text, including with multi-byte text.
13. Opening an index whose schema version differs recreates it and marks every catalog session pending.

## H21 History service (size M, Sonnet)

**Files:** `src/service.rs`, `src/service/{worker,watch,status}.rs`. **Dependencies:** `notify = "9"`,
`notify-debouncer-full = "0.8"` (file-change notifications, section 2.3).

```rust
pub struct HistoryConfig {
    pub dir: PathBuf,              // <data dir>/index
    pub debounce: Duration,        // 500 ms
    pub rescan_every: Duration,    // 10 min
    pub poll_every: Duration,      // 60 s for roots that cannot be watched
    pub load_threads: usize,       // 4
    pub commit_every: usize,       // 500 sessions, or
    pub commit_interval: Duration, // 2 s
}
pub struct HistoryService { /* worker thread handle, channel, catalog, index, registry */ }
impl HistoryService {
    pub fn start(config: HistoryConfig, registry: SourceRegistry) -> Result<Self, HistoryError>;
    pub fn on_change(&self, notify: Box<dyn Fn(u64) + Send + Sync>); // revision; at most once per second
    pub fn list(&self, filter: &SearchFilter, after: Option<&ListCursor>, limit: usize) -> Result<ListPage, HistoryError>;
    pub fn search(&self, query: &SearchQuery) -> Result<Vec<SearchResult>, HistoryError>; // hits joined with the catalog
    pub fn load(&self, key: &SessionKey) -> Result<LoadedSession, HistoryError>; // live read from the agent's store
    pub fn status(&self) -> ServiceStatus;
    pub fn refresh(&self, agent: Option<AgentId>);
    pub fn upsert_dirigent(&self, meta: SessionMeta, transcript: Transcript, dirigent_session: String);
    pub fn stop(self);             // finishes the current batch, joins the worker
}
```

All methods block (the server calls them through `spawn_blocking`); only the worker writes (section 1.6).

**Acceptance tests** (with fixture copies in temporary directories and short intervals):

1. Starting over the Claude fixtures reaches idle with three indexed sessions; `search("README")` returns the basic
   session with its title and project.
2. Appending a record to a fixture file makes its new words searchable within five seconds through the watcher, and
   the change callback reports a higher revision.
3. Deleting a session file removes it from `list` and `search`.
4. A store directory created after start is picked up by polling.
5. Stopping and starting again over the same directory reads no session (a counting source wrapper asserts zero
   `read_meta` and `load` calls).
6. `upsert_dirigent` with a key that a Claude file also has keeps the file's record and the link; with a new key the
   session is listed with `dirigent_session` set.
7. A source failing on one location reports `failed: 1` in the status; the other sessions are indexed.
8. A burst of 100 appends calls the change callback at most twice.
9. `stop` returns within two seconds while an initial index of 2,000 generated sessions is running.

## H22 Server and protocol integration (size M, Sonnet, after approval of section 3)

Implements sections 3.1 to 3.3: the types and protocol additions, `crates/dirigent-server/src/routes/history.rs`
(every call through `spawn_blocking`; request limits as in 3.2; a malformed key is `BadRequest`, an unknown one
`NotFound`), `HISTORY_OPEN` on top of P1-A5's resume, `HistoryChanged` through P1-A5's global events,
`upsert_dirigent` from the session forwarding task
after `TurnEnded` and on close (at most once per session per two seconds), `ServerConfig` and the Docker and README
notes. With `DIRIGENT_HISTORY=0` the status reports the service as disabled and list and search return nothing.

H22 also depends on P1-A5's tasks that add `agent_session_id`, resume and global events.

**Acceptance tests** (`crates/dirigent-server/tests/acceptance_history.rs`, real listener, `CLAUDE_CONFIG_DIR`
pointing at a copy of H0's fixtures through the server's `SourceEnv`):

1. `HISTORY_LIST` returns the three fixture sessions newest first with every field.
2. `HISTORY_SEARCH` returns hits with snippet ranges; the agent filter narrows them.
3. `HISTORY_TRANSCRIPT` for the basic session returns exactly H0's expected items; an unknown key is 404; a key
   naming a path (`claude-code:../../etc/passwd`) is 404 and reads nothing outside the store.
4. `HISTORY_STATUS` lists the Claude source with three sessions, `watching: true`.
5. A WebSocket client receives `HistoryChanged` after a fixture file is appended.
6. A fake-agent session driven through Dirigent appears in `HISTORY_LIST` after its turn ends, with
   `dirigent_session` set.
7. Every history route answers 401 without the token.
8. `dirigent-bench` cold start and idle RSS stay within budget with history enabled on an empty home.
9. `HISTORY_OPEN` on the basic fixture session creates a Dirigent session for `claude-code` in `/home/dev/demo` whose
   transcript equals H0's expected items and whose `agent_session_id` is the fixture's session id; opening it again
   returns the same Dirigent session instead of a second one.

## H23 History UI (size M, Haiku, after H22)

Implements section 3.4 in `crates/dirigent-ui` with the existing transcript components. **Acceptance tests**
(`cargo test -p dirigent-ui`, native, like P0's T6): 1 snippet rendering turns highlight ranges into marked spans,
escapes the text, ignores ranges outside it or off character boundaries; 2 filter state maps to
`HistoryListRequest` and `HistorySearchRequest` exactly; 3 typing debounces search requests (one request for a
burst within 150 ms); 4 a `HistoryChanged` with a higher revision refetches the visible page once, a lower or equal
one does nothing; 5 grouping by project keeps the newest-first order within each group; 6 `just ui-build` succeeds
and the commit message states the `.wasm` size change. The list renders only visible rows, so 10,000 entries keep
the session-list budget of ARCHITECTURE.md section 7 (60 fps scrolling).

## H24 Search benchmark (size S, Haiku, after H21)

A `history_search_p95_ms` metric in `dirigent-bench` (lower is better, budget 50 ms): generate 100,000 sessions with
ten turns each from a fixed seed (a 20,000-word vocabulary with Zipf frequencies, 150 to 400 words per turn, five
agents, 40 projects, 18 months of times), index them through `HistoryIndex` (index time reported, not budgeted),
then run 200 queries from a fixed list (one to three words across the frequency range, phrases, prefixes, half with
an agent or date filter) through `HistoryService::search` and report p50, p95 and p99. A `--history-sessions` flag
sets the corpus size; the smoke test uses 1,000. The index is generated into the bench's temporary directory and
deleted afterwards.
