# History

History lists the sessions your agents recorded in earlier runs, grouped by project. Search finds text inside them,
you can read a session's transcript, and you can continue one in Dirigent (see Continuing a past session).

## Browsing

Open the History tab next to the session list.

- The list shows the 200 newest sessions. Each project forms a group, and sessions without a project are under
  "No project". Inside a group the newest session comes first.
- A row shows the title, or the agent's session id when the agent wrote no title, how long ago it was updated, and
  the models it used.
- Select a title to read its transcript below the list. The transcript is read from the agent's own files each
  time you open it, and it shows only your messages and the agent's messages. Tool calls, plans and notices are
  left out.
- The date control limits the list to sessions updated in the last 7 or 30 days. "Any date" removes the limit.
- Only the rows near the visible part of the list are drawn, so long lists stay smooth to scroll.

## Searching

Type in the search box. The search starts about 150 ms after you stop typing. Each result shows the session title
and an excerpt with the matching words highlighted. Search covers all sessions, not only the 200 in the list.

Select a result to open its transcript scrolled to the matching message. If the match is in the title, the
transcript opens at its start. Clear the box to return to the list.

## Status

The status line under the controls shows one of these:

- "Indexing N of M sessions…" while the index is being built.
- "Up to date" when every agent's files were read.
- "Some sources could not be read", followed by one line per agent, for example "codex: 2 files could not be
  read". The sessions that were read still appear.
- "History is turned off on this server." when the server runs with `DIRIGENT_HISTORY=0`. The list and search are
  then empty.

The list reloads by itself when the index changes.

## Continuing a past session

Open a transcript and select "Open live session" to continue it in Dirigent. Dirigent creates a session for the same
agent and folder, with the earlier conversation as its starting point, and shows it in the Sessions pane. Nothing
starts until you send a message: then the agent resumes the earlier session. Opening the same past session again
shows the session you already have, not a copy.

The button is not shown for sub-agent sessions or for sessions with no working folder.

## Not yet

- There are no agent or model filters in the page yet.
- Sessions older than the newest 200 are reachable through search only.
