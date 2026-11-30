# Golden files of the catalog types

Each `*.json` here is the wire form of one catalog type or variant. `tests/p1_catalog_golden.rs` deserialises every
file into its type, re-serialises it with `serde_json::to_string_pretty` (plus a final newline) and compares the bytes.
A changed wire name, field order or default therefore fails the test.

Adding a file: write it by hand in the pretty-printed form serde emits (2-space indent, fields in struct declaration
order, `null` for absent options), add a line to the `golden!` list in `p1_catalog_golden.rs`, and run
`cargo test -p dirigent-types --test p1_catalog_golden`. The coverage test fails if a file has no line in that list.

Updating a file deliberately: a wire change is a contract change (see `docs/plans/P1-contracts.md`), so change the
type and the golden file in the same commit, state the change in the commit body, and check that the change is
additive: new fields must be `#[serde(default)]`, enum variants only added. Never rewrite a golden file just to make a
failing test pass; if the test fails after a refactor, the refactor changed the wire form and must be fixed or
justified.
