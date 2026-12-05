# P2 git manual gates

Manual gates of the P2 git plan. A pull request that touches the git UI or the diff engine must attach the evidence
listed here. Automated gates (fmt, clippy, tests) are separate and listed in the builder brief.

## G-diff: diff window latency in a real browser

Purpose: the first window of a 10,000-line diff must mount within the budget.

Steps:

1. Build the UI: `just ui-build`, then serve the built app locally (127.0.0.1 only).
2. Load the 10,000-line fixture diff in a real browser (Chrome or Firefox, not a headless shim).
3. In the page console, wrap the signal update that mounts the first window, reading `performance.now()` before and after it.
4. Run the measurement 5 times; reload between runs.
5. Compute p95 over the 5 samples. It must be under 100 ms.

Evidence the PR must contain: the browser name and version, the five raw timings, the p95 value, and the console snippet
used to measure.

## G-merge: merge editor end to end

Purpose: a conflicted merge can be resolved and committed in the browser.

Steps:

1. Create the fixture repository with `FixtureRepo::conflicted_merge` and open it in the app.
2. Open the conflicted file from the Changes tab; the merge editor shows the conflicts.
3. Resolve every conflict with the choice buttons, then "Save and mark resolved".
4. Choose "Continue" in the operation banner and commit the merge.
5. Run `git log --graph --oneline` in the fixture repository.

Evidence the PR must contain: the `git log --graph` output as text, and a screenshot of the Log tab showing the merge commit.

## G-git-image: runtime image carries git (GIT17)

Purpose: the runtime image provides git 2.36 or newer.

Steps:

1. Build the runtime image from the Dockerfile.
2. Run `git --version` inside the image.
3. Check that the git panel shows no "git 2.36 or newer is required." message against a repository.

Evidence the PR must contain: the `git --version` output from the image and the panel state after opening a repository.

## Result

A PR is ready for review only when G-diff, G-merge and G-git-image have their evidence attached.
