# Benchmark baseline

`baseline.json` is the reference of `dirigent-bench` (`just bench` compares a run with it and exits 1 on a budget failure
or a regression above 10 %).

Recorded for P1 (December 2026) on an idle Intel Core i5-9400 (6 cores at 2.9 GHz, 30 GB RAM, ext4 on SSD) with nothing
else running: release builds of `dirigent` and `dirigent-bench` (`lto = "fat"`, `codegen-units = 1`), a full run with the
default 100,000-session history corpus, `dirigent-bench --write-baseline`.

| Metric | Result | Budget |
|---|---|---|
| Server cold start, median | 40.0 ms | < 50 ms |
| Server idle RSS | 19.2 MB | < 60 MB |
| Agent token to screen path (event added latency), p95 | 0.94 ms | < 16 ms |
| WebAssembly payload, gzip | 1.04 MB | < 2 MB |
| Open a transcript | 37.6 ms | < 300 ms |
| Search across 100,000 sessions, p95 | 26.2 ms | < 50 ms |

The budget table also names first paint, composer keystroke latency, scrolling at 60 fps and the 10,000-line diff; those
are measured in a browser and by the phase 2 tasks that add them, and are not in this baseline yet.

Record a new baseline only on a quiet machine of this class, after reading the numbers, and say so in the commit.
