# Capabilities

The Capabilities page lists what each agent has installed: skills, plugins, extensions, packages and prompts. The list
comes from the agent itself, so it shows what the agent really loads, not what Dirigent guesses.

## Where the list comes from

- Hermes: the output of the agent's own skill listing command.
- Pi: the output of the agent's own package listing command.
- ACP agents: the metadata the agent sends when a session starts. Dirigent runs no extra process for these.

Dirigent runs only the agent's configured executable, with a clean environment that does not pass on Dirigent's own
settings or any secret. A listing command that takes more than 10 seconds is stopped, together with the processes it
started. Its output is capped at 1 MiB, and every line is cleaned of terminal control characters. Lines longer than the
cap are skipped.

## Refreshing

The list is kept for 60 seconds. Press Refresh to probe the agent again at once. When a probe fails, the page shows an
error view; the error text of the agent is cut to 500 characters.

## Unsupported agents

An agent with no listing command gets an error or unsupported answer rather than a made-up list. The exact display for
that case was not checked on this build host.

## What is verified

The parsers for the three listing formats and the cache rules are tested with fixtures written by hand. The page and its
route were not run against a real Hermes or a real Pi on this build host. Both checks are manual gates in
`docs/user/manual-gates-p4.md`.
