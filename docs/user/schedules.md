# Schedules

Schedules are the work that runs without you sitting in front of a conversation. This page covers four things: the
Automations you save in Dirigent, the single Schedules list that shows them together with the jobs your other agents
run, the personal agent, and the notifications that tell you when an agent is done or needs you.

## 1. Automations

An Automation is a saved composer: a prompt, the agent that runs it, a working directory, and when it runs. Automations
run headless, so a scheduled run happens whether or not a browser tab is open. Each run starts a new conversation with
that agent, and the conversation appears in your session history like any other.

To create one, open the Schedules screen and choose New automation. Give it a name, the prompt, the agent, and the
working directory. Then choose when it runs:

- A cron expression with five fields: minute, hour, day of the month, month and weekday. For example `30 2 * * *` runs
  every day at 02:30. Aliases such as `@daily` and expressions with a seconds field are refused.
- No expression, which makes the Automation on demand only. Use Run now to start it.

The time zone is part of the schedule. The expression is read in the zone you choose, so `30 2 * * *` in Europe/Berlin
and in UTC are different instants. Choose the zone where you want the times to mean something to you.

Each Automation has these controls:

- Run now starts one run immediately. It does not change the next scheduled run.
- Pause stops the scheduled runs. An Automation that is paused has no next run until you resume it.
- Resume starts the schedule again from the current time. Runs that were missed while the Automation was paused are not
  replayed, so resuming does not start a burst of catch-up runs.
- Run history lists the runs of this Automation, newest first, with the state of each: running, succeeded, failed or
  interrupted.
Names are unique among your Automations, a name can be up to 120 characters, and a prompt up to 20,000 characters.

### What happens when Dirigent restarts

A run that is in progress when Dirigent stops is marked interrupted the next time it starts. Dirigent does not run it
again. An agent turn can have side effects such as edits or commands, so repeating it could do the work twice. If you
want the work done again, use Run now.

## 2. The Schedules list

The Schedules screen shows one list that merges three sources. Each row has a source badge:

- automation: an Automation saved in Dirigent. You manage it on this screen.
- hermes: a cron job of a Hermes agent. It is stored by Hermes, and you manage it in the Admin tab under Schedules
  (see [admin-pages.md](admin-pages.md)).
- prime: a heartbeat or goal of a Prime agent. Prime runs it. You can inspect and manage it from this list.

Dirigent does not copy Hermes or Prime jobs into its own storage. The list reads them from the agent each time you open
it, so the list shows what the agent has now. If an agent is not running or cannot be reached, its rows are missing
from the list and the screen says so.

Hermes and Prime rows have no time zone column, because the agent keeps its own. Automation rows show the zone they are
evaluated in.

The list shows each row's schedule, its next run and its actions. Sort order follows the next run, so the soonest run
is first.

## 3. Time zones and daylight saving time

Automations use the rules of the clock in their zone. Two cases matter.

A wall-clock time that does not exist on a spring-forward day fires at the first moment after the gap. An Automation at
`30 2 * * *` in Europe/Berlin on 28 March 2027 does not have a 02:30 that day, because the clocks jump from 02:00 to
03:00. It fires at 03:00 CEST, which is 01:00 UTC.

A wall-clock time that occurs twice on a fall-back day fires once, at the first occurrence. An Automation at
`30 2 * * *` in Europe/Berlin on 31 October 2027 fires once at 02:30 CEST, which is 00:30 UTC. It does not fire again
at the second 02:30, which is 01:30 UTC. The next run is the following day at 02:30 CET.

In a zone without daylight saving time, such as UTC, the same expression fires at the same local time all year.

## 4. The personal agent

The personal agent is a long-lived assistant with a persona and rules that you set. It keeps its own timeline and
memory files, so it keeps its context when you change the agent it thinks with (its brain). Switching the brain does
not erase the timeline or the memories.

You can hand a piece of work out from the personal agent. In this version a hand-off starts a conversation with another
agent. Handing work to the task board is not offered yet.

## 5. Notifications

Dirigent can send a browser notification when an agent finishes a turn or needs your input. Notifications arrive with
the tab closed, because your browser's push service delivers them.

The notifications control is on the personal agent screen. To turn them on, choose Turn on notifications. Your browser
asks for permission. If you deny it, the control says notifications are blocked and you can change that in the browser's
site settings.

To turn them off, choose Turn off notifications on the same control. Dirigent removes this browser's subscription, so no
more notifications are sent to it. Turning off in one browser does not affect another browser where you turned them on.

If your browser does not support notifications, the control says so and nothing else changes.

## 6. Limits to know about

- Scheduled runs use the time zone and the expression as saved. They do not adjust when your computer's clock changes.
- Dirigent must be running for a schedule to fire. A stopped server fires nothing, and the runs that were due while it
  was stopped are not replayed.
- Hermes and Prime rows are only as current as the agent that holds them.
