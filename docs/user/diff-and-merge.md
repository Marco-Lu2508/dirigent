# Diff and merge

This page covers how a file's diff is shown, and how to resolve a conflict in the merge editor. The Changes, Log and other tabs are described in [Git](git.md).

## Opening a diff

Select a file in the Changes tab, or a commit in the Log tab, to see its diff. The diff header shows the path (with the old path first when a file was renamed), and the count of added and removed lines as "+<n> −<n>".

## Split and inline views

The diff has two layouts. The toolbar button reads "Show split" when the diff is inline, and "Show inline" when it is split.

- Inline shows the old and new lines one after another.
- Split shows the old side and the new side in two columns.

The layout you choose is saved and used the next time you open a diff.

## Word highlights

Tick " Word diff" in the toolbar to mark the changed words inside a changed line. Word highlights are computed only for lines up to 2,000 bytes. A longer line shows the plain line-level change.

## Whitespace

Tick " Whitespace" to hide whitespace-only changes. The diff reloads with the option applied. Whitespace is hidden from the diff only; the files are not changed.

## Truncated, binary and special files

Some diffs are shown partly or not at all. The header area shows a note instead of the text:

- "Diff truncated: only part of the file is shown." A file with more than 50,000 lines of diff is cut at that point.
- "Binary file: no text diff." Used for binary files other than images.
- "Image changed: no preview in this view." Used for image files whose preview is not shown here.
- "Submodule change." Used when a submodule's commit changed.

## Image diffs

For a changed image, the view has two sides, labelled "old" and "new". A side that does not exist (for an added or deleted file) shows "none (added)" or "none (deleted)". Each side shows the image with its size in bytes. If the image cannot be previewed, the side shows "No preview" with its size.

## Resolving a conflict in the merge editor

Choose "Merge" on a conflicted file in the Changes tab to open the merge editor. Its title is "Merge editor: <file>".

The editor has four columns:

- "Ours" is your side of each change.
- "Base" is the common ancestor. Show it with the "Show base" checkbox in the toolbar; it is hidden by default.
- "Theirs" is the other side.
- "Result" is the file as it will be saved.

Each chunk of the file is labelled. A chunk is "Unchanged", "Ours only", "Theirs only", "Both" or "Conflict". Only "Conflict" chunks need a decision. Each conflict has buttons for the choice:

- "Take ours"
- "Take theirs"
- "Both (ours first)"
- "Both (theirs first)"
- "Base" (keep the common ancestor text)

The result column shows the text the choice produces. Its heading is "Result", and the merged text is shown as "Merged result".

### Moving and undoing

The toolbar has these buttons:

- "Previous conflict" and "Next conflict" move between conflicts. The counter shows the number of conflicts left, followed by the words conflicts left.
- "Accept all ours" and "Accept all theirs" choose one side for every remaining conflict.
- "Undo" and "Redo" step back and forward through your choices.
- "Reset" sets every conflict back to the default choice and discards your manual edits. It also clears the undo and redo history.

### Manual edits

You can type in the result column. When you do, the card "You edited the result by hand; choices are locked" appears, and the choice buttons no longer change the result. Choose "Discard manual edits" to remove your typing and return to the choices.

### Saving

"Save and mark resolved" is enabled once every conflict has a choice, or once your manual edit has no conflict markers left. The result is then saved as the file's content. When all conflicts are resolved, the operation banner in the Git panel offers "Continue", described in [Git](git.md).

If the file changes on disk while the editor is open, the editor shows "The file changed on disk, reload" with a "Reload" button. Reloading reads the file again, so check your choices before you press it.

### Whole-file conflicts

Some conflicts cannot be resolved line by line, such as a file deleted on one side and changed on the other. The editor then shows the note "This conflict can only be resolved as a whole file" with the reason, and offers whole-file actions:

- The button of the side that deleted the file reads "Keep deleted". The other side's button reads "Keep ours" or "Keep theirs".
- Check the Result column before you choose one of these buttons. In the source, the label and the action of these buttons appear not to line up for whole-file conflicts; this was not exercised in a browser.
- "Delete file".

## Keyboard shortcuts in the merge editor

The shortcuts work when focus is in the merge panes. They do nothing while focus is in the result text area, so you can type there freely.

| Key | Action |
|---|---|
| n | Next conflict |
| p | Previous conflict |
| 1 | Take ours |
| 2 | Take theirs |
| 3 | Both (ours first) |
| z | Undo |
| Shift+Z | Redo |
