# P4 manual gates

These checks need a real browser, a real agent CLI or a reference laptop. None of them was run on the build host, so
none of them is part of the automated tests. The owner records each result in the pull request description, not in this
repository.

| Gate | Steps | Result |
|---|---|---|
| BRW-01 | An agent fills a scripted form in a real Chromium while the user watches the viewer. | not run |
| BRW-02 | Takeover pauses the agent; annotations reach the next prompt. | not run |
| CANVAS-01 | 200 items pan and zoom at 60 fps on the reference laptop. | not run |
| CAP-02 | An installed MCP server is callable from the next ACP session. | not run |
| CAP-03 | A skill pack installs and removes with no residue in the home tree. | not run |
| MCP | Add, confirm and remove an MCP server against a real agent configuration. Check the assumed paths `~/.acp/mcp.json` and `~/.hermes/mcp.json`. | not run |
| Capabilities | The capabilities page lists the real output of Hermes and Pi. | not run |
| Share page | The share page sends the URL, title and console errors with the next prompt. | not run |
| Generative UI | A `dirigent-ui` block renders in the chat; an invalid block shows as raw text. | not run |
| Bench | `cargo run -p dirigent-bench -- browser_budget` run after `just ui-build`, with the bundle measured. | not run |
