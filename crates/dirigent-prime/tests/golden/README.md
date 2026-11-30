# Goldens for the Prime mapper

`s1.json` is the list of `SessionEventKind` values that `map_golden.rs` gets by replaying
`tests/fixtures/s1-basics.jsonl` through one `MapState`: our prompt, the attach response, then every session event.

Update a golden only when the mapping rules changed on purpose (a row of `docs/plans/P1-prime-mapping.md`, or a
contract type in `dirigent-types`). Do not update it to make a failing test pass.

1. Run `UPDATE_GOLDEN=1 cargo test -p dirigent-prime --test map_golden`.
2. Read `git diff tests/golden`. Every changed line must trace to the rule you changed.
3. Commit the golden together with the code change and say why in the commit body.

A change to the fixture itself (re-recording) follows the recording notes in `tests/fixtures/`; update the
golden after it, with the same review.
