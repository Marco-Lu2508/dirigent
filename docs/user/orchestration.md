# Orchestration

Agents can start other agents, run tasks in their own worktree, ask you questions, and be stopped with one switch.
This page describes what each part does and what has been checked. The end-to-end tests drive the real server
with scripted fake agents only. No real Codex or Claude Code session was run against these features, so how a real
agent behaves (what it asks, how it ends a turn) is not verified here.

## Delegation

A parent session can hand work to a child session of another agent. The child runs on its own transcript. When it
ends, the parent gets exactly one summary line (outcome, number of turns, the start of the last message). The child's
messages are not copied into the parent, and the child's prompt does not appear there either.

- The outcome is `done`, `failed`, `stopped` or `budget exceeded`.
- A chain may be three sessions deep, and a session cannot delegate to the agent of one of its ancestors.
- A child has limits (runtime, turns, optional cost). Reaching one stops the child.
- While the halt is engaged (see Halt) a delegation is refused with "halted".

Verified: a scripted parent delegates to a scripted child and its transcript holds one `done` summary and nothing
of the child's conversation.

## Agent sessions

A session an agent started shows where it came from: its origin is the parent session (and the delegation), not you.

- You can stop any child. An agent session can stop only the delegations it started; a request that names another
  agent session is refused with 403, and nothing is stopped.
- Approving, rejecting, the halt and `sandbox = off` are for you only. A request made on behalf of an agent session
  gets 403.

Verified: the origin shows the parent, a stop from another agent session is 403 and leaves the child running, and your
stop closes it and writes a `stopped` summary into the parent.

## Tasks and review

A task is a piece of work for one agent in its own git worktree under `DIRIGENT_HOME/tasks/<task>/` on a branch
`dirigent/task/<task>-<run>`. The main worktree is not written to before you approve.

1. Create the task (title, prompt, base branch). Run it. The agent works in the worktree.
2. When the agent finishes, the task is in review. The diff shows the files the run changed against its base commit.
3. Approve merges the task branch into the base branch (a merge commit). The main worktree must be on that branch.
   A merge that stops on conflicts is aborted, nothing changes, and the task stays in review.
4. Reject removes the worktree and the branch.

The merge uses the author identity of Settings > Git. Without one, git refuses the merge commit.

Limits worth knowing:

- A task with a cost limit stops at its first turn when the driver reports no cost. Today no driver reports cost, so
  set a runtime or turn limit instead.
- A task made from a forge issue or pull request gets a prompt that contains only the title today (the body is not
  fetched), inside a fixed template that marks it as data.
- `sandbox = required` needs a container engine; without one the run is refused and nothing is created. Only you may
  choose `sandbox = off`; the choice is audited.

Verified (fake agent, real git): the worktree is under `DIRIGENT_HOME/tasks/`, `git status --porcelain` of the main
repository is empty before approve, `out.txt` exists in the main worktree only after approve, and reject removes the
worktree and the branch.

## Ask-user

When an agent asks a question, what happens depends on the policy of the run. Tasks and delegations default to
`fail_closed`.

- `ask_user`: the question is shown and the run waits.
- `fail_closed`: the agent gets an explicit "no answer"; for a task the state becomes `needs_input` and you can answer later.
- `auto_default`: the question's explicit default option is used and the audit log records it.

For a task in `needs_input` you answer, or dismiss the question. A dismissal reaches the agent as the literal
`{"status":"dismissed"}`, and the task goes back to running.

Verified: a question during a task moves it to `needs_input`; after a dismissal the scripted agent received exactly
`{"status":"dismissed"}`; the state sequence is running, needs_input, running, and the audit log has `asked` then
`dismissed`. The policies `auto_default` and the timeout of an unanswered dialog are covered by unit tests of the
driver crate, not by this end-to-end run.

## Halt

The halt is a kill switch for all orchestration. Engaging it refuses new delegations and tasks at once and stops every
running delegation and task session. A stopped task becomes `halted` and keeps its worktree.

- Releasing the halt restarts nothing. A halted task stays halted until it is released explicitly (the state machine's
  release event, which moves it to queued). There is no button or route for that event yet.
- An engaged halt survives a restart of the server.

Verified: with two delegations and one task running, halt stopped all three well within the 2 second bound (the test
prints the measured time); after release nothing was started again and the task stayed halted.
