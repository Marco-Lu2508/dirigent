"""The synthetic sessions (see scenarios.py). Each helper call goes through Hermes' persistence code."""
import json


def populate(store, h):
    from agent.context_compressor import SUMMARY_PREFIX, _SUMMARY_END_MARKER
    from persistence.conversation.messages import CONTENT_REFUSED_NOTICE

    listing = []

    def declare(sid, lineage="root", parent=None):
        listing.append({"session_id": sid, "lineage": lineage, "parent_id": parent})

    # 1. plain conversation: reasoning, a successful and a failed tool call, an image part.
    a1 = h.session(store, "20260101_000000_aaaa01", "acp", h.T0, title="Plain chat")
    h.msg(store, a1, 1, "user", "Hello there")
    h.msg(store, a1, 2, "assistant", "Let me look.", reasoning_content="Think first.",
          tool_calls=(h.call("call-1", "terminal", {"command": "ls"}),), finish_reason="tool_calls")
    h.msg(store, a1, 3, "tool", json.dumps({"output": "a.txt", "exit_code": 0}), tool_call_id="call-1",
          tool_name="terminal")
    h.msg(store, a1, 4, "assistant", "One file: a.txt.", finish_reason="stop")
    parts = [{"type": "text", "text": "What is this?"},
             {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}}]
    h.msg(store, a1, 5, "user", parts)
    h.msg(store, a1, 6, "assistant", "A picture.", reasoning="Short thought.", finish_reason="stop")
    h.msg(store, a1, 7, "assistant", "", tool_calls=(h.call("call-2", "patch", {"path": "a.txt", "old_string": "a",
          "new_string": "b"}),), finish_reason="tool_calls")
    h.msg(store, a1, 8, "tool", json.dumps({"success": False, "error": "no match"}), tool_call_id="call-2",
          tool_name="patch")
    declare(a1)

    # 2. a todo result (also a plan).
    a2 = h.session(store, "20260101_010000_aaaa02", "cli", h.T0 + 100, title="Plan work")
    h.msg(store, a2, 101, "user", "Plan the work")
    todos = {"todos": [{"id": "1", "content": "Write tests", "status": "in_progress"},
                       {"id": "2", "content": "Ship", "status": "pending"}], "summary": {"total": 2}}
    h.msg(store, a2, 102, "assistant", "", tool_calls=(h.call("call-t", "todo", {"todos": todos["todos"]}),),
          finish_reason="tool_calls")
    h.msg(store, a2, 103, "tool", json.dumps(todos), tool_call_id="call-t", tool_name="todo")
    h.msg(store, a2, 104, "assistant", "Plan saved.", finish_reason="stop")
    declare(a2)

    # 3. display kinds: refused, failed turn, steer, process notices, hidden and model-only rows.
    a3 = h.session(store, "20260101_020000_aaaa03", "tui", h.T0 + 200, title="Odd rows")
    h.msg(store, a3, 201, "user", "First question")
    h.msg(store, a3, 202, "assistant", "First answer", finish_reason="stop")
    h.msg(store, a3, 203, "user", "A refused ask", display_kind="content_refused",
          display_metadata={"content_refused": {"notice": CONTENT_REFUSED_NOTICE}})
    h.msg(store, a3, 204, "assistant", "The turn failed: provider error", display_kind="failed_turn")
    h.msg(store, a3, 205, "user", "Also check the logs", display_kind="steer")
    h.msg(store, a3, 206, "user", "Background process finished", display_kind="process_complete")
    h.msg(store, a3, 207, "user", "internal bookkeeping", display_kind="internal_notification")
    h.msg(store, a3, 208, "assistant", "hidden scaffolding", display_kind="hidden")
    h.msg(store, a3, 209, "user", "merged for the model only", display_metadata={"model_only": True})
    h.msg(store, a3, 210, "assistant", "Last answer", finish_reason="stop")
    declare(a3)

    # 4. compaction: archived rows stay on display, the summary becomes a handoff row.
    a4 = h.session(store, "20260101_030000_aaaa04", "acp", h.T0 + 300, title="Compacted")
    h.msg(store, a4, 301, "user", "Start the migration")
    h.msg(store, a4, 302, "assistant", "", tool_calls=(h.call("call-m", "terminal", {"command": "make"}),),
          finish_reason="tool_calls")
    h.msg(store, a4, 303, "tool", json.dumps({"output": "ok", "exit_code": 0}), tool_call_id="call-m",
          tool_name="terminal")
    h.msg(store, a4, 304, "assistant", "Built.", finish_reason="stop")
    h.msg(store, a4, 305, "user", "Now the tests")
    h.msg(store, a4, 306, "assistant", "Running them.", finish_reason="stop")
    from persistence.conversation.messages import NewMessage

    summary = (SUMMARY_PREFIX + "\n## Goal\nMigrate the build.\n\nThe 4 compacted message(s) remain fully "
               "preserved.\n" + _SUMMARY_END_MARKER)
    replacement = [
        NewMessage(role="user", content=summary, timestamp=h.T0 + 307, compressed_summary=True),
        NewMessage(role="user", content="Now the tests", timestamp=h.T0 + 305),
        NewMessage(role="assistant", content="Running them.", timestamp=h.T0 + 306, finish_reason="stop"),
    ]
    store.messages.compact(a4, replacement)
    h.msg(store, a4, 308, "user", "And lint")
    h.msg(store, a4, 309, "assistant", "Lint is clean.", finish_reason="stop")
    declare(a4)

    # 5. compression lineage: the parent ended with `compression`, the child continues it.
    a5 = h.session(store, "20260101_040000_aaaa05", "acp", h.T0 + 400, title="Long chat")
    h.msg(store, a5, 401, "user", "Parent question")
    h.msg(store, a5, 402, "assistant", "Parent answer", finish_reason="stop")
    store.sessions.end(a5, "compression")
    declare(a5)
    a6 = h.session(store, "20260101_040100_aaaa06", "acp", h.T0 + 410, parent=a5, title="Long chat")
    h.msg(store, a6, 411, "user", "Child question")
    h.msg(store, a6, 412, "assistant", "Child answer", finish_reason="stop")
    declare(a6, "compression", a5)

    # 6. branch, reset and sub-agent children of the plain session.
    a7 = h.session(store, "20260101_050000_aaaa07", "acp", h.T0 + 500, lineage="branch", parent=a1,
                   title="Branched")
    h.msg(store, a7, 501, "user", "Branch question")
    h.msg(store, a7, 502, "assistant", "Branch answer", finish_reason="stop")
    declare(a7, "branch", a1)
    a8 = h.session(store, "20260101_060000_aaaa08", "tui", h.T0 + 600, lineage="reset", parent=a2, title="Reset")
    h.msg(store, a8, 601, "user", "After the reset")
    h.msg(store, a8, 602, "assistant", "Fresh start", finish_reason="stop")
    declare(a8, "reset", a2)
    a9 = h.session(store, "20260101_070000_aaaa09", "subagent", h.T0 + 700, lineage="subagent", parent=a1,
                   title="Check the tests")
    h.msg(store, a9, 701, "user", "Check the tests")
    h.msg(store, a9, 702, "assistant", "All green", finish_reason="stop")
    declare(a9, "subagent", a1)

    # 7. read-only sources.
    b1 = h.session(store, "20260101_080000_aaaa10", "cron", h.T0 + 800, title="Nightly")
    h.msg(store, b1, 801, "user", "Run the nightly job")
    h.msg(store, b1, 802, "assistant", "Done", finish_reason="stop")
    declare(b1)
    b2 = h.session(store, "20260101_090000_aaaa11", "telegram", h.T0 + 900, title="Chat")
    h.msg(store, b2, 901, "user", "hi")
    h.msg(store, b2, 902, "assistant", "hello", finish_reason="stop")
    declare(b2)

    resumable = {"local", "cli", "tui", "desktop", "acp"}
    for entry in listing:
        record = store.sessions.get(entry["session_id"])
        entry.update({
            "id": entry["session_id"], "title": record.title or "", "source": record.source,
            "model": record.model, "cwd": record.cwd,
            "message_count": store.messages.display_count(entry["session_id"]),
            "resumable": record.source in resumable and entry["lineage"] != "subagent",
        })
    return listing
