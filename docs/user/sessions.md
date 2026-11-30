# Sessions

The sidebar lists your sessions grouped by project. Click a session to open it in the main pane.

## Groups

- Each project has its own group, in the order the projects were set up. An empty project is still shown, so you can start a session in it.
- Sessions that belong to no project are under "No project".
- Within a group the newest session is first.
- Archived sessions are hidden. Use "Show archived" to list them under "Archived (n)".

## Session menu

Open a session's menu with the "…" button next to it. The items depend on the session:

- Rename: edit the name in place. Enter saves, Escape cancels. A name has 1 to 200 characters.
- Archive: stops the session and moves it to the archived list. It is unavailable while the agent is working; stop the session first.
- Restore: moves an archived session back to the active list.
- Resume: starts a closed or failed session again without sending a message.
- Delete: asks for confirmation, then removes the session, its transcript and its attachments permanently.

Delete asks for confirmation in a dialog; press Cancel or Escape in the dialog to keep the session.

## New session

Each agent has a "New session" button in the Agents list. The agent and project in the new session start from the defaults in your settings, `general.default_agent` and `general.default_project`.
