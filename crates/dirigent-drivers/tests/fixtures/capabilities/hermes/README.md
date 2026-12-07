# hermes capability fixtures

These files were HAND-WRITTEN to the documented output format of the agent's listing command (`hermes skills list`, the rich table printed by `do_list` in `hermes_cli/skills_hub.py`).
No real CLI was available when they were written. They MUST be replaced by a captured real output of a pinned
version of the agent (record the version here) before the parser is trusted against the real tool.

The test `tests/capabilities.rs` compares the parser output with the rows of the fixture table, so a
captured replacement keeps the same checks if its expected rows are updated next to it.
