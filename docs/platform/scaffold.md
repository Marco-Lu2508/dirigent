# Scaffolding a new project

Dirigent can create a new project from a bundled template, with a live preview of the result (feature PLAT-10 in
[FEATURES.md](../FEATURES.md)).

## Create a project

1. Choose "New project" and pick a template from the list.
2. Enter a project name. Names are 1 to 64 characters of lowercase letters `a-z`, digits `0-9` and hyphens `-`.
3. Choose the parent folder. It must be inside your workspace and must not be a symbolic link.
4. Create the project. The interface shows the new folder and opens the live preview.

Dirigent creates a new folder and copies the template files into it, replacing the placeholder `{{name}}` with the project
name. It never overwrites an existing file, and it refuses to create the folder if it already exists.

## Templates

Only the bundled templates are available for now. A template is a folder with a `template.toml` manifest and the files
to copy. Templates are read from the server's templates folder; a template that contains an unsafe path or a link is
refused.

No shell command runs and no script or hook executes during scaffolding. Files are copied as text, and the placeholder
replacement is the only change made to them.

## After scaffolding

The project is a normal project in your workspace. Build and run it with the commands in its own README, and the live
preview shows the result of the build. Whether a scaffolded project builds is checked by its template's own tests, not
by Dirigent.
