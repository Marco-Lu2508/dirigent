# Backup and restore

Dirigent can write an encrypted backup of its data and restore it on the same or a fresh instance (feature PLAT-05 in
[FEATURES.md](../FEATURES.md)). This page covers the backup file and the restore steps.

## What a backup contains

A backup covers one or more of these scopes:

- **Settings:** the settings document of the instance.
- **Projects:** the project list and project-level state.
- **Tasks:** tasks and their run history.

Choose the scopes when you create the backup. Agent binaries and the sandbox images are not part of a backup; they are
reinstalled from the catalog.

## Encryption

The backup is encrypted with a passphrase using the `age` format. There is one passphrase per backup file. Keep the
passphrase somewhere safe: without it the backup cannot be opened, and Dirigent cannot reset it for you.

The file starts with a small header that names the format and its version, so a file that is not a Dirigent backup is
refused before any decryption is tried.

## Creating a backup

1. Open the backup settings and choose the scopes to include.
2. Enter the passphrase twice.
3. Save the file. The interface shows its path and size.

The backup is streamed to disk while it is written, so a large workspace does not need to fit in memory.

## Restoring a backup

Restore is always two steps, and nothing is written until you confirm the second one.

1. **Plan.** Choose the backup file and enter its passphrase. Dirigent decrypts and checks the whole file, then shows
   the plan: the files it would write and the settings it would change. A wrong passphrase or a damaged file stops
   here, with an error that does not reveal the passphrase.
2. **Confirm.** Read the plan and confirm. Dirigent then writes the files.

A restore refuses to overwrite an existing file unless the plan lists it and you confirm. Archive entries that are not
plain files of the known set, or that would be written outside the instance's data folder, are refused.

## Verifying a restore

After a restore, open Settings and Projects and check that the expected projects and tasks appear. A restore on a fresh
instance should reproduce the settings, projects and tasks of the backed-up instance.

## Limits and notes

- The backup format is versioned. A backup made by a newer version of Dirigent is refused by an older one.
- Configuration sync (through a file or WebDAV) is not covered by this page yet. It will be documented with the sync
  feature.
