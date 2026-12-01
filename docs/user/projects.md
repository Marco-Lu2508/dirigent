# Projects

A project is a folder that Dirigent knows about. Sessions can belong to a project, and each project can keep a setup
script and any number of run scripts. Scripts run in the project folder.

## Add a project

Open the Projects panel. Enter the absolute path of the folder (for example `/home/you/work/app` on Linux or macOS,
`C:\work\app` on Windows) and an optional name. If you leave the name empty, Dirigent uses the folder name.
The path must exist and be a directory. Names can be up to 80 characters.

## Edit a project

Select a project in the list. Under its name you can change the name, and the colour as `#rrggbb`, then press
Save project. Leave a field empty to keep it unchanged.

## Remove a project

Select the project and press Remove project. Its sessions and files stay; only the project entry is removed.
Runs of the project's scripts stop.

## Scripts

A project has at most one setup script. It prepares the folder, for example by installing dependencies. A project
can have any number of run scripts, for example a test command or a dev server.

To save a script, choose its kind, enter a name (1 to 60 characters) and a command (1 to 8192 characters), then
press Save script. Scripts run through `sh -c` in the project folder.

## Run a script and see its output

Press the Run button next to a script. The output appears in the run view below the script list. The header shows
the status (Running, Succeeded, Failed or Stopped), the elapsed time and the exit code. A chip next to each script
shows the exit code of its last run.

The output pane is scrolled to the newest line while you follow the output. Scroll up to read earlier output; the
pane stops following until you scroll back to the bottom.

Programs run without a terminal, so keyboard input is not available to them. Output keeps the colours and cursor
movements that a terminal would show, but Dirigent shows only the text.

Press Stop run to stop a running script. It receives a termination signal and is killed after 3 seconds if it does
not exit.

## Attach output to a prompt

Select part of the output with the mouse or keyboard, then press Attach selection to next prompt. The selected text
is added to the composer as a terminal output attachment and sent with your next prompt.
