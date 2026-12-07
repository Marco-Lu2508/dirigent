# MCP servers

Dirigent can add a Model Context Protocol (MCP) server to an agent's configuration. An added server is first shown as
pending. It starts only after you confirm it, so an agent never gains a new tool without you seeing it first.

## What you can do

- Scan: read the MCP servers already in an agent's configuration file.
- Add: enter a server. Dirigent shows a preview: the command or URL, the working directory, the names of the environment
  variables and the transport. The server stays pending until you confirm.
- Confirm: starts the pending server for the next session of that agent.
- Remove: deletes the server's entry from the agent's configuration. Only that entry's bytes change.

## Secrets

A server that needs a token refers to a secret by name, in the form `secret://name`. Dirigent resolves the reference
when the server starts. The value is never written to the configuration file, to a log or to an error message.

A plain value in an environment variable is refused, and the refusal does not repeat the value. Put the value in the
secret store and refer to it.

## Transports and limits

- stdio servers need an absolute command. Dirigent never starts a shell for them.
- http servers need an `https` address, or a loopback address for local testing.
- Each config file is written through a temporary file that is then renamed, so a crash does not leave half an entry.
- A configuration path that is a symlink leading outside your home directory is skipped and never read.

## Where the configuration files are

Dirigent reads and writes the MCP entries of these agents:

- ACP agents: `~/.acp/mcp.json`
- Hermes: `~/.hermes/mcp.json`

These paths are assumed, not verified. They are the paths the code uses. The file format each agent really reads was
not checked against a real agent on this build host, so the scan may find nothing, or an add may be written where the
agent does not look. Check each path against your agent's documentation before you rely on it. The manual gate in
`docs/user/manual-gates-p4.md` covers this.

## What is verified

The validation rules, the entry editing, the secret references and the symlink refusal are tested natively. Adding,
confirming and removing a server against a real agent configuration, and calling the server from the next ACP session,
have not been run. They are manual gates.
