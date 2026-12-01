# Queue, steer and keyboard shortcuts

The composer at the bottom of a session has three ways to send while the agent is busy.

- **Send** starts a new turn. It is available only when the session is idle.
- **Queue** adds your message to a list. The queued messages are sent one after another, one each time a turn ends normally.
- **Steer** delivers your message into the running turn. Some agents cannot do this; the Steer button is then disabled with the reason "This agent cannot take messages while it works. Your message is queued instead." Use Queue for those agents.
- **Stop** cancels the running turn.

## Keyboard shortcuts

| Action | Default shortcut | When |
|---|---|---|
| Send | Enter | idle |
| Queue | Enter | busy |
| Steer | Mod+Enter (Cmd+Enter on macOS, Ctrl+Enter elsewhere) | busy, if the agent supports it |
| New line | Shift+Enter | always |
| Stop | Escape | busy |

You can change these in Settings, under Shortcuts. Send and Queue can share one key, because one applies while idle and the other while busy. Enter during IME composition never sends.

## The queue

The queue sits above the message box. Each row shows the first 120 characters of a message and how many attachments it has.

- Edit: change the text in place. Enter saves, Escape cancels.
- Up and Down: move a message earlier or later in the order.
- Remove: delete one message.
- Clear: delete all queued messages.

If a turn is cancelled or fails, the queue pauses and shows "Queue paused. Resume or clear it." Use Resume queue to continue, or Clear queue to drop the messages. While the queue is paused, Enter on an idle session sends directly.

If you try to queue while the server reports that the queue is not empty, the message stays in the box with the error "The queue is not empty."

## Sending errors

When the server refuses a message, the text stays in the message box and the error appears below it. Messages the agent refuses appear verbatim, for example "This agent does not accept images."
