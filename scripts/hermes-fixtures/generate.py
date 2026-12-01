#!/usr/bin/env python3
"""Differential fixture generator for Dirigent's Hermes history (P1-HMH6).

Builds a synthetic Hermes `state.db` with Hermes' OWN persistence code (the SQLite backend under `persistence/`),
inside a THROWAWAY `HERMES_HOME`, then exports what Hermes itself would show for every session: the rows of its
`session.transcript` verb (`gateway.session_stored_reads.read_page`, which applies the display projection of
`persistence/conversation/messages.py` `TranscriptView.DISPLAY`, the compression lineage and `_history_to_messages`).

Run (needs a Hermes source tree with its virtualenv; never point it at a real Hermes home, it refuses to):

    scripts/hermes-fixtures/generate.py --hermes /path/to/hermes-agent \\
        --work /opt/data/cache/scratch/hmh6/gen --out crates/dirigent-hermes/tests/fixtures/history

The script re-executes itself with `<hermes>/.venv/bin/python`. No API key, no network, no `hermes` command is run:
only the persistence modules are imported. Output (all synthetic): `state.db`, `sessions.json` (the listing a
gateway answers), `expected/<session id>.json` (Hermes' projection rows, in page order) and `meta.json` (the Hermes
version the files came from). The APIs used were checked against `persistence/conversation/messages.py`
(`TranscriptView.DISPLAY`, `TranscriptRead`, `NewMessage`, `compact`) and `gateway/session_stored_reads.py`.
"""
import argparse
import json
import os
import shutil
import sqlite3
import subprocess
import sys
from pathlib import Path


def parse():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--hermes", required=True, help="Hermes source tree (contains persistence/ and gateway/)")
    ap.add_argument("--work", required=True, help="throwaway HERMES_HOME (created, must not be a real home)")
    ap.add_argument("--out", required=True, help="directory that receives the fixtures")
    return ap.parse_args()


def guard(work: Path):
    """Refuses a work dir that already looks like a used Hermes home (it has a state.db we did not make)."""
    marker = work / ".hmh6-throwaway"
    if work.exists() and not marker.exists() and any(work.iterdir()):
        sys.exit(f"refusing to use {work}: not empty and not made by this script")
    if work.exists():
        shutil.rmtree(work)
    work.mkdir(parents=True)
    marker.write_text("throwaway home of scripts/hermes-fixtures/generate.py\n")


def main():
    args = parse()
    hermes = Path(args.hermes).resolve()
    work = Path(args.work).resolve()
    if os.environ.get("HMH6_INNER") != "1":
        guard(work)
        python = hermes / ".venv" / "bin" / "python"
        env = {"PATH": "/usr/bin:/bin", "HOME": str(work), "HERMES_HOME": str(work), "HMH6_INNER": "1",
               "TMPDIR": str(work), "PYTHONDONTWRITEBYTECODE": "1"}
        inner = [str(python), str(Path(__file__).resolve()), "--hermes", str(hermes), "--work", str(work),
                 "--out", str(Path(args.out).resolve())]
        sys.exit(subprocess.call(inner, env=env, cwd=work))
    sys.path.insert(0, str(hermes))
    sys.path.insert(0, str(Path(__file__).parent))
    import scenarios

    out = Path(args.out).resolve()
    store = scenarios.open_store(work)
    listing = scenarios.build(store)
    scenarios.close(store)
    pin_times(work / "state.db", listing)
    write_outputs(hermes, work, out, listing)


def pin_times(db: Path, listing: list):
    """Session start times come from the wall clock; pin them to the first message so a rerun gives the same
    files. This is the one direct write to the throwaway store, and it touches no column Dirigent derives data from."""
    con = sqlite3.connect(db)
    con.execute("UPDATE sessions SET started_at = (SELECT MIN(timestamp) FROM messages m WHERE m.session_id = sessions.id) - 1.0")
    con.execute("UPDATE sessions SET ended_at = (SELECT MAX(timestamp) FROM messages m WHERE m.session_id = sessions.id) "
                "WHERE ended_at IS NOT NULL")
    con.commit()
    for entry in listing:
        start, last = con.execute("SELECT started_at, (SELECT MAX(timestamp) FROM messages WHERE session_id = s.id) "
                                  "FROM sessions s WHERE id = ?", (entry["session_id"],)).fetchone()
        entry["started_at"], entry["last_active_at"] = start, last
    con.close()


def write_outputs(hermes: Path, work: Path, out: Path, listing: list):
    import scenarios

    if out.exists():
        shutil.rmtree(out)
    (out / "expected").mkdir(parents=True)
    con = sqlite3.connect(work / "state.db")
    con.execute("PRAGMA wal_checkpoint(TRUNCATE)")
    con.close()
    shutil.copy(work / "state.db", out / "state.db")
    # Hermes keeps its store in WAL mode; the copy keeps the header and has no -wal file after the checkpoint.
    keep = sqlite3.connect(out / "state.db")
    keep.execute("PRAGMA journal_mode=WAL")
    keep.execute("PRAGMA wal_checkpoint(TRUNCATE)")
    keep.close()
    store = scenarios.open_store(work)
    for entry in listing:
        rows = scenarios.projection(store, work, entry["session_id"])
        (out / "expected" / f"{entry['session_id']}.json").write_text(json.dumps(rows, indent=1, sort_keys=True) + "\n")
    scenarios.close(store)
    (out / "sessions.json").write_text(json.dumps(listing, indent=1, sort_keys=True) + "\n")
    version = ""
    for line in (hermes / "hermes_cli" / "__init__.py").read_text().splitlines():
        if line.startswith("__release_date__"):
            version = line.split("=", 1)[1].strip().strip('"')
    schema = sqlite3.connect(out / "state.db").execute("SELECT MAX(version) FROM schema_version").fetchone()
    meta = {"hermes_release": version, "schema_version": schema[0] if schema else None,
            "generator": "scripts/hermes-fixtures/generate.py"}
    (out / "meta.json").write_text(json.dumps(meta, indent=1, sort_keys=True) + "\n")
    print(f"wrote {len(listing)} sessions to {out} (hermes release {version})")


if __name__ == "__main__":
    main()
