# Git

The Git panel shows the Git repository of the project you are working in. You can see the changed files, stage and commit them, switch branches, keep work in a stash, and manage worktrees. Diffs and the merge editor are described in [Diff and merge](diff-and-merge.md).

## Requirements

- Git 2.36 or newer must be installed on the machine that runs Dirigent. If it is older, the panel shows "git 2.36 or newer is required." If git cannot be found, it shows "git is not installed on this machine."
- Choose a repository in the panel's "Repository" selector. If the folder is not a repository, the panel shows "This folder is not a Git repository." and offers "Create repository".
- Until you pick a repository, the panel shows "Choose a repository to see its changes."

## Tabs

The panel has five tabs: Changes, Log, Branches, Stash and Worktrees.

## Changes

The Changes tab lists changed files in four groups: "Conflicts", "Staged changes", "Changes" and "Untracked". Each row has a status letter. Select a file to see its diff in the pane beside the list; until the diff is ready the pane shows "Loading diff…", and when no file is selected it shows "Select a file to see its diff."

Each group has a "Select all in" control, and each file has buttons for its state:

- "Stage" moves a file to "Staged changes".
- "Unstage" moves it back.
- "Discard" throws away the changes in the file.
- "Merge" appears for a conflicted file and opens the merge editor.

The diff pane has the same "Stage", "Unstage" and "Discard" buttons, so you can act on a file while reading its diff. Hunk staging works from the text diff: you stage or unstage one piece of a file instead of the whole file.

### Discard confirmation

"Discard" asks before it runs. For a tracked file the dialog reads "Discard changes?". If the file is untracked, it reads "Discard changes and delete untracked files?" The dialog has "Cancel" and "Discard". Nothing is discarded until you choose "Discard". Press Escape to close the dialog without discarding.

### Ignore

The file menu has no "Ignore" action in this release. The action is hidden because the server route for it is not in the app yet, so you cannot add a file to `.gitignore` from the panel. Add the entry to `.gitignore` by hand.

## Commit

The commit box sits under the changes list.

- Type the message in the box labelled "Commit message". Its first line is the subject; the counter reads "Subject <n> / 72 characters" and turns into a warning when the subject is longer than 72 characters.
- " Amend" replaces the last commit instead of creating a new one.
- " Sign off" adds a Signed-off-by line.
- Next to the options, the number of staged files is shown, followed by the word staged. "Commit" stays disabled until a message is written and at least one file is staged (or Amend is set).

### Generating a message

"Generate" asks the commit-message agent to write a message from the staged diff. Generation is never automatic: nothing is sent until you click "Generate".

The agent is chosen in this order: the commit-message agent set in the settings, otherwise the agent of the most recently updated active session in the same project. The panel does not show the agent's name, so check the setting if you need to know which agent receives the diff.

The first time you click "Generate" in a page session, a notice appears: "Sends the staged diff to the commit-message agent." Choose "Continue" to proceed. Only then is the staged diff sent to that agent's model provider. Nothing is sent when you do not click "Generate".

While the agent works, the box shows "Generating…" and a "Cancel" button. Cancel stops the request and leaves the message box as it was. The message box fills in only when generation finishes, so you can still edit the text before you commit.

If the commit fails, the error appears in the box below the buttons.

## Branches

The Branches tab has two lists, "Local" and "Remote". A branch that another worktree has checked out is marked "Branch is checked out in <worktree>", with a "Show worktrees" link.

Each branch has these actions:

- "Checkout" switches to the branch. If you have uncommitted changes, the panel offers "Stash and switch" instead, which stashes the changes first.
- "Open worktree" is shown for a branch that a worktree holds. In this release it only switches the panel to the Worktrees tab. It does not open the worktree folder; use "Open as project" on the Worktrees tab for that.
- "Delete" deletes the branch after a confirmation "Delete branch <name>". A branch that is not fully merged needs "Force delete" and shows the note "Force delete: the branch is not fully merged". Branches with no unique commits show "No commits are unique to this branch."

Use "New branch" to create a branch. Its form has "Name" and "Start point" (which defaults to "HEAD") and a "Switch to it" checkbox. Names are checked as you type; for example, "A branch name cannot start with '-' or '.'." and "A branch name cannot contain '..' or '@{'."

## Stash

Use "Stash changes" to save the working changes. The form has a "Message" field, "Include untracked files" and "Keep index". "Stash" saves them and "Cancel" closes the form.

Each stash entry has "Apply" (keeps the stash), "Pop" (applies it and removes it) and "Drop". "Clear stash" deletes all stashes after a confirmation with "Clear all stashes". If there are no stashes, the list says "No stashes.". A stash that conflicts with your current files shows "Conflicts in: <files>".

## Worktrees

A worktree is a second working folder for the same repository, so you can work on another branch without switching the first one.

- "Add worktree" opens a form with "Branch", "New branch" and "Start point", and a "Folder" field. The folder field shows a suggested name made from the branch as a placeholder; type your own name to change it. "Create" makes the worktree and "Cancel" closes the form. "Open as new project" in the form registers the new worktree as a project and selects it.
- Each worktree row has "Open as project", "Switch" and "Remove". "Remove" asks "Remove worktree?"; a worktree with uncommitted changes needs "Force remove".

"Open as project" makes the worktree folder a project of its own in Dirigent. "Switch" opens that worktree's project; it does not change the folder of the session you are in.

In the composer, the "Switch worktree" selector (its option list starts with "Worktree") appears when the repository has more than one worktree. Choosing a worktree opens a new session in that worktree. The current session stays as it was.

## Log

The Log tab lists the commits of the current branch under "Commit log", with the author and the path filter fields "Author" and "Path". Use "Load more" to read older commits. The "Commits" list shows the graph and the branch names, such as "HEAD -> main".

To move the branch to an earlier commit, choose "Reset to here…" on a commit. The dialog offers three modes:

- "Soft": commits leave the branch, but their changes stay staged.
- "Mixed": commits leave the branch, and their changes stay in the working folder, unstaged.
- "Hard": commits and changes are lost. Use it only when you are sure.

The dialog first shows a preview of the commits that would leave the branch. Confirm with "Reset", or close the dialog with "Cancel".

## Merge and rebase in progress

When a merge or rebase stops at conflicts, a banner shows "Merge in progress: 2 conflicts left" or "Rebase in progress: 1 conflict left", with the remaining count. The banner has two buttons:

- "Continue" finishes the operation once every conflict is resolved and saved.
- "Abort" cancels the operation after a confirmation "Abort the operation?". The dialog says "Discard the merge and return to the state before it?" and has "Cancel" and "Abort". Abort returns the branch to its state before the merge or rebase, so any resolution you made is lost.

Resolve conflicts in the merge editor, described in [Diff and merge](diff-and-merge.md).

## Diff options

The diff toolbar keeps its options in the settings file under the `git` key. This release has no Git page in the settings; the options are on the toolbar itself:

- The layout button reads "Show split" or "Show inline".
- " Word diff" highlights the changed words inside a line.
- " Whitespace" hides whitespace-only changes.

The layout and both checkboxes are saved when you change them, so they apply the next time you open a diff.

## Limits

To keep the panel responsive, large output is cut:

- A file listing shows at most 5,000 files. A longer list is cut and marked as truncated.
- One file's patch is read up to 8 MiB.
- One file's diff shows at most 50,000 lines. A longer diff is marked "Diff truncated: only part of the file is shown."

## Repositories with programs in their configuration

Some repository configuration can run programs, for example `core.fsmonitor`, `core.hooksPath`, a `filter.*` driver or a `credential.helper`. The server then refuses writes to that repository until it is trusted for the current server run. The refusal names up to five of the risky keys, with the server's wording, and says that confirmation is needed to continue.

In this release the panel shows that refusal as an error message; it has no button to confirm trust. Trust is granted only through the server's trust route, which the panel does not call yet. Until then, remove the risky key from the repository's config, or run the write with the git command line. Trust only repositories you know.

## Not in this release

- Fetch, pull and push are not available. The panel cannot update a remote, so use a terminal for those steps.
- "Ignore" is hidden for the reason above.
- "Open worktree" on a branch only switches tabs (see Branches).
