# Settings

The settings page lives in the Settings tab of the navigation bar. Every change is saved on the Dirigent server at once; the page shows the value the server stores, so another open browser tab updates too.

A control that the server refuses keeps its old value and shows the server's message next to it.

## General

- Default agent and default project: preselected when you start a new session. Leave the field empty to choose each time.
- Project roots: one absolute folder per line. Projects must live under one of these folders. Leave it empty to allow any folder.

## Conversation

- Name sessions after their first prompt: on by default.
- Pause the queue after a cancelled or failed turn: on by default. When off, queued messages start right after a cancelled or failed turn.
- Show thoughts expanded: off by default.
- Largest fork replay, in characters: how much of a session a fork carries over as hidden context. Default 60,000; allowed 1,000 to 500,000.

## Attachments

- Largest image, in bytes: default 10 MiB.
- Largest text file, in bytes: default 256 KiB.
- Most attachments per message: default 8, allowed 1 to 20.
- Largest total per message, in bytes: default 25 MiB.

## Shortcuts

Each shortcut is a key chord such as `Enter`, `Shift+Enter` or `Mod+Enter`. `Mod` is Cmd on macOS and Ctrl on other systems.

To change a shortcut, activate its button, then press the new key combination. Press Escape to cancel without changing anything. If the new chord is already used by another action in the same group, the page shows the conflict and keeps waiting; press another combination or press Escape.

Send and New line form one group. Queue, Steer, New line and Cancel turn form another group. Send and Queue may share the same chord, because only one of them applies at a time.

## Appearance

- Colour theme: Follow the browser (default), Light or Dark. Follow the browser uses your system's light or dark setting.
- Text size: Small (90 %), Medium (100 %, default) or Large (115 %).

## System

Shows the protocol version the page was built for.

## Where settings are stored

Settings are stored on the Dirigent server, not in the browser. The browser keeps no settings in local storage, session storage, IndexedDB or cookies.
