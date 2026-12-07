# Skill packs

A skill pack is a folder of skill files for one agent, described by a manifest. Dirigent installs a pack into the agent's
skill directory, records every file it wrote, and removes exactly those files when you remove the pack.

## The manifest

Each pack folder holds a `pack.toml`:

```toml
name = "example-pack"
version = "1.0.0"
agent = "hermes"

[[files]]
path = "example/SKILL.md"
sha256 = "<64 lowercase hex characters>"
```

- `name`, `version` and `agent` are required. `version` must be a semantic version.
- Every file of the pack is listed with its SHA-256 digest. Dirigent checks each digest before it installs.
- A file path must be relative to the pack folder. A path that is absolute, contains `..`, or leads outside the folder
  through a symlink is refused, and no file is read.
- The manifest is at most 64 KiB. Unknown fields are refused.

## Installing

Install from a local folder. Dirigent checks the manifest and every digest, then copies the files into the agent's skill
directory. It refuses to overwrite a file that is not part of an installed pack (a conflict), and it refuses a
destination that is a symlink. Nothing is written when a check fails.

## Removing

Remove deletes the files that the index lists for that pack, then removes the index entry. A directory is removed only
when it is empty afterwards. A file you added to the same folder is kept.

## Adopting and backing up

Adopt registers skill files that already exist, without moving them. Dirigent hashes them and records them in the index.

Backup writes a `.tar` of an installed pack to the Dirigent data folder, under `backups/skills`. The archive can be
restored into an empty folder, and the restored manifest hashes verify.

## What is verified

The manifest rules, the digest checks, the index round trip and the removal rules are tested with fixture packs. The
install, remove and adopt steps were not run against a real agent's skill directory on this build host. The install
and remove round trip, with a check that the home folder tree is byte-identical afterwards, is a manual gate in
`docs/user/manual-gates-p4.md`.
