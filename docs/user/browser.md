# Browser

The browser pane lets you watch and steer a Chromium tab that an agent drives, hand the page over to yourself, point at
parts of a page for the agent, and share a page's console errors with it.

## Enabling Chromium

The browser service needs a Chromium binary. Dirigent looks for one on the search path. To use a specific binary, set
`browser.chromium` in the settings to its path. When no Chromium is found, the Browser tab shows that the browser is not
available on this server, and the agent cannot open tabs.

## Allow-list

The agent may open only the hosts you allow. Set `browser.allow_hosts` in the settings to a list of exact hosts (for
example `docs.example.com`) or `*.suffix` patterns (for example `*.example.com`). The list holds at most 200 entries.
By default the list is empty, so the agent can open no page. A navigation to a host outside the list is refused, and
the pane shows a notice.

## Viewing a page

Open the Browser tab. The page of the selected tab is shown as an image, refreshed as the agent works. A marker shows
where the agent's pointer is. Each agent session may hold up to `browser.max_tabs_per_session` tabs (1 to 16, default 4).
One tab is shown at a time; pick another with the tab buttons above the page.

## Taking over

Press Take over to control the page yourself. While you hold the browser, the agent's actions are paused, and your clicks,
typing and key presses on the page are sent to the browser. Input is limited to 30 events per second. Press Hand back to
the agent to return control. Only you can take over or hand back the browser of your own session.

## Annotations

Press Annotate, then drag a box over the part of the page you mean. Write a note in the form and press Add annotation.
The annotation is kept for the next prompt you send to the open agent session, and it appears as a chip above the
composer. A note holds at most 2,000 characters and a session at most 50 pending annotations. A box must lie inside the
page.

## Sharing a page

Press Share page with the agent. The page's URL, title and console errors travel with the next prompt of the open
session, so the agent can see what you see. The status line below the buttons reports how many console errors were
shared. Only text from the page is shared; nothing is run on your behalf.

## Limits

- Frames above 1 MiB are dropped, and the pane shows a notice. Smaller frames replace each other, so the image may skip
  frames on a slow connection.
- Typing is limited to 4,000 characters per action.
- Downloads are limited to `browser.download_limit_bytes` (default 50 MiB).
- Page text (titles, console errors, addresses) is shown as plain text and never as markup.

## Limits and what is verified

The limits above are enforced in the browser service, not only in the pane. The browser itself, the takeover, the
annotations and the share page were written and tested against a fake CDP server; no real Chromium was run for this
release. Their behaviour in a real browser is a manual gate, listed in `docs/user/manual-gates-p4.md`.
