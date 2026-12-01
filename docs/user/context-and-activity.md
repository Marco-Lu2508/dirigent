# Context meter, compaction and activity

## Context meter

The composer footer shows how full the agent's context window is, as a ring and a percentage. Hover the meter to see the token counts and, when the agent reports one, the cost.

- Below 70 %: normal colour.
- 70 % to 89 %: warning colour.
- 90 % and above: danger colour.
- Dirigent never estimates the value. If the agent does not report its usage, the meter says "Context usage: not reported by this agent".

## Compact

The Compact button asks the agent to shorten its context by sending its own compaction command. It is enabled only when:

- the agent advertises a compaction command, and
- the session is idle.

When it is disabled, the reason is shown next to it: "This agent has no compaction command." or "Wait for the current turn to finish."

In the transcript, a compaction appears as a divider headed "Context compacted". While the compaction runs, the divider shows a progress note. When the agent shares a summary, expand "Summary" on the divider to read it. A failed or cancelled compaction shows its status on the divider.

## Activity

The Activity tab lists sessions that need you, grouped in this order:

1. Waiting for you (a permission answer or input is pending)
2. Running
3. Failed
4. Cancelled
5. Finished

Within a group the newest entries come first. Select a session's name to open it. Failed, cancelled and finished entries have a Clear button; once cleared they leave the list. "Clear all handled" clears every handled entry at once. Waiting and running entries cannot be cleared, because they are still in progress.
