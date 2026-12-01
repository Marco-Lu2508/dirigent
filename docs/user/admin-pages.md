# Admin pages

The Admin tab manages the state a Hermes agent keeps for itself: its skills, its memory, its scheduled jobs and its
profiles. Dirigent does not edit the agent's files. Each change goes through the agent's own interface, so what you see
here is what the agent reads.

Pick the agent in the Agent list at the top of the tab. Use the tabs, or the arrow keys, Home and End while a tab has
focus, to move between the four pages.

## Skills

The skills are grouped by category. Skills without a category are listed under Uncategorised.

- On or Off turns a skill on or off for the agent. A skill the agent locks against changes shows a disabled button.
- Select a skill's name to open its source. The editor shows the Markdown source, and the preview below it shows the
  rendered Markdown. Save writes the source back to the agent. An empty skill is refused.

## Memory

The agent keeps two memories, each with a character budget:

- MEMORY holds what the agent noted for itself.
- USER holds what the agent knows about you.

The line under each heading shows the characters used and the budget, for example `1200 / 2200 characters`. It turns red
when the memory is over its budget.

- Edit changes an entry's text. Save refuses blank text.
- Delete removes the entry.

If the entry changed elsewhere since the page loaded, the agent refuses the save. The page then shows a message and
reloads the list, so you can see the current text before you edit again.

## Schedules

The table lists the agent's scheduled jobs with their schedule, state and next run.

- Pause stops an active job from running. Resume starts a paused job again.
- Run now runs the job once, outside its schedule.
- Stop ends a job for good. It never runs again.
- Delete removes the job.

Completed and cancelled jobs only offer Delete.

To create a job, fill in the schedule (for example `every 30m`, a cron expression or a single time) and the prompt, then
choose Create job. Name is optional. Each job runs in a new session.

Select a job's name to show its runs below the form. Each run lists its state and how long it ran.

## Profiles

The list shows the agent's profiles. The default profile is marked.

- Create: fill in the name and an optional description, then choose Create profile.
- Rename: choose Rename on a profile, change the name or description, then choose Save name.
- Delete: asks for confirmation first. Choose Delete profile to remove it, or Keep it to cancel. Deleting the default
  profile needs another profile for sessions that name it.

A profile name cannot be blank and cannot contain a slash.

## When something fails

Each page shows the agent's error above the list. Common cases:

- 401: this browser is no longer paired. Pair it again.
- 404: the item no longer exists. Reload the page.
- 409: the item changed elsewhere, so nothing was saved. Reload and try again.
- 503: the agent is not reachable. The message says why, for example that the agent is not running.
