"""Scenarios of the differential generator: sessions written through Hermes' persistence code. Runs inside the
Hermes virtualenv (imported by `generate.py`); every text is invented, no user data."""
import json
from pathlib import Path

T0 = 1767225600.0  # 2026-01-01T00:00:00Z

# What each scenario session is meant to be, stated by hand (lineage and resumability are Dirigent's rules,
# `docs/plans/P1-hermes.md` 3.3 and `P1-hermes-interfaces.md` 4); Hermes' own stores do not hold them as columns.
EXPECTED = {}


def open_store(home: Path):
    from persistence.core.context import ProfileScope
    from persistence.sqlite import SQLiteBackend

    scope = ProfileScope(home, "fixture")
    backend = SQLiteBackend({scope.hermes_home_key: home / "state.db"})
    store = backend.open(scope)
    store._fixture_backend = backend
    return store


def close(store):
    try:
        store._fixture_backend.close()
    except Exception:  # best effort: the files are copied after a checkpoint anyway
        pass


def projection(store, home: Path, session_id: str):
    """Hermes' own `session.transcript` rows of a session: every page of `read_page`, oldest first."""
    from gateway import session_stored_reads as reads

    rows, after = [], None
    for _ in range(1000):
        page, key, _through = reads.read_page(store, session_id, "oldest", after, 100, profile_home=home,
                                              inline_images=False)
        rows.extend(page)
        if not page or key == after:
            break
        after = key
    return rows


def session(store, sid, source, started, lineage=None, parent=None, title=None, model="model-a", cwd="/tmp/work"):
    from persistence.conversation.sessions import NewSession, SessionLineageKind

    kind = {None: SessionLineageKind.NONE, "branch": SessionLineageKind.BRANCH, "reset": SessionLineageKind.RESET,
            "subagent": SessionLineageKind.DELEGATE}.get(lineage, SessionLineageKind.NONE)
    store.sessions.create(NewSession(session_id=sid, source=source, model=model, cwd=cwd,
                                     parent_session_id=parent, lineage_kind=kind))
    if title:
        store.sessions.set_title(sid, title)
    return sid


def msg(store, sid, n, role, content, **kwargs):
    from persistence.conversation.messages import NewMessage

    return store.messages.append(sid, NewMessage(role=role, content=content, timestamp=T0 + n, **kwargs))


def call(call_id, name, arguments):
    return {"id": call_id, "call_id": call_id, "type": "function",
            "function": {"name": name, "arguments": json.dumps(arguments)}}


def build(store):
    from scenarios_rows import populate

    listing = populate(store, sys.modules[__name__])
    return listing


import sys  # noqa: E402  (used by build)
