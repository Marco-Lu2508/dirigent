# Fork and edit

Fork starts a new session from an earlier point of a conversation. The original session stays as it was.

## Fork from a reply

Hover an agent reply and choose "Fork from here". The new session holds the conversation up to and including that reply, and it opens in the main pane. The button is available only after the reply is finished. While the agent is still writing, the button is disabled with the note "Wait for the reply to finish."

## Edit from a message

Hover one of your messages and choose "Edit from here". The new session holds everything before that message, and the text of the message is placed in the composer so you can change it. Send the edited text to continue in the new session.

Both actions are also reachable with the keyboard: the action row appears when a message has focus, and Tab moves to its button.

## The fork banner

A forked session shows a banner at the top of its transcript:

- "Forked from “<title>” at this reply" after a fork from a reply.
- "Forked from “<title>” before this message" after an edit.

Hover the banner to see what carries over: the agent receives the visible conversation as text with your first message, and file changes are not reverted.

## What a fork does not do

- It does not revert file changes the agent made in the project. If the agent edited files before the point you forked from, those edits are still there.
- The agent does not share a live memory with the original session. It receives the earlier conversation as text, so it may summarise or interpret it differently.
- You cannot fork a reply while its turn is still running.
