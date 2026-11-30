#!/usr/bin/env python3
"""Checks the Phase 1 parallel schedule (docs/plans/P1-schedule*.md): ids, dependencies, waves and file ownership.

Usage: python3 docs/plans/P1-schedule-check.py [schedule files...]   (default: every P1-schedule*.md next to this file)

Generalises P1-conversation-check.py from one plan to all five. Format it reads:
- `## Wave N` headings (N = 0 for merged work). Every table row below such a heading whose first cell is a task id
  belongs to wave N; `###` subheadings stay in the wave, any other `##` heading ends it. Columns are found by their
  header names: `ID`, `Needs`, `Creates`, `Modifies` (the other columns are for people).
- `Needs`: task ids separated by commas. An id in parentheses is a file-order dependency: the task edits a file an
  earlier task edits too, so it must not start before that task merged. Both kinds are checked the same way.
- `Creates` and `Modifies`: paths in backticks. A trailing `/` names a directory (it covers everything below it);
  `{a,b}` expands; a `!` right after the closing backtick marks a file the task rewrites. A created file counts as
  rewritten, so it is never shared within a wave, append-only point or not.
- The append-only registration points are the first backticked pattern (fnmatch) of each `- ` bullet in the section
  `## Append-only registration points`.

Fails on:
1. a malformed or duplicate id, or a dependency on an unknown id;
2. a dependency cycle;
3. a dependency in the same or a later wave;
4. two tasks of one wave touching the same path, unless it is an append-only point that neither task rewrites;
5. two tasks of different waves touching the same path (append-only points excepted unless one side rewrites it)
   where the later task does not depend on the earlier one, directly or transitively: it could start first.
"""
import fnmatch
import glob
import os
import re
import sys
from itertools import combinations

HERE = os.path.dirname(os.path.abspath(__file__))
FILES = sys.argv[1:] or sorted(glob.glob(os.path.join(HERE, "P1-schedule*.md")))
ID_RE = re.compile(r"^[A-Z][A-Z0-9]{1,3}-[A-Za-z0-9]+$")
PATH_RE = re.compile(r"`([^`]+)`(!?)")


def expand(path):
    """Expands the first `{a,b}` group of a path, recursively."""
    m = re.search(r"\{([^{}]*)\}", path)
    if not m:
        return [path]
    return [p for alt in m.group(1).split(",") for p in expand(path[: m.start()] + alt + path[m.end():])]


def cells(line):
    return [c.strip() for c in line.strip().strip("|").split("|")]


def parse(files):
    tasks, append_only, problems = {}, [], []
    for path in files:
        wave, header, section = None, None, None
        for number, line in enumerate(open(path, encoding="utf-8"), 1):
            if line.startswith("## "):
                section = line[3:].strip()
                m = re.match(r"Wave (\d+)\b", section)
                wave, header = (int(m.group(1)) if m else None), None
                continue
            if section and section.startswith("Append-only registration points") and line.startswith("- "):
                m = PATH_RE.search(line)
                if m:
                    append_only.append(m.group(1))
                continue
            if wave is None or not line.startswith("|"):
                continue
            row = cells(line)
            if row and row[0] == "ID":
                header = {name: i for i, name in enumerate(row)}
                continue
            if header is None or not row or set(row[0]) <= set("-: "):
                continue
            where = f"{os.path.basename(path)}:{number}"
            tid = row[0]
            if not ID_RE.match(tid):
                problems.append(f"{where}: malformed task id {tid!r}")
                continue
            if tid in tasks:
                problems.append(f"{where}: duplicate task id {tid} (first at {tasks[tid]['where']})")
                continue
            columns = header

            def get(name, row=row, columns=columns):
                return row[columns[name]] if name in columns and columns[name] < len(row) else ""

            needs = re.findall(r"\(?\b[A-Z][A-Z0-9]{1,3}-[A-Za-z0-9]+\b\)?", get("Needs"))
            touched = {}
            for column in ("Creates", "Modifies"):
                for raw, bang in PATH_RE.findall(get(column)):
                    for p in expand(raw):
                        touched[p] = touched.get(p, False) or bool(bang) or column == "Creates"
            tasks[tid] = {"wave": wave, "where": where, "needs": [n.strip("()") for n in needs],
                          "paths": touched, "model": get("Model"), "size": get("Size")}
            if wave > 0 and not touched:
                problems.append(f"{where}: {tid} names no file it creates or modifies")
    return tasks, append_only, problems


def overlap(a, b):
    return a == b or (a.endswith("/") and b.startswith(a)) or (b.endswith("/") and a.startswith(b))


def shared(ta, tb, append_only):
    """Paths two tasks both touch that are not a harmless append-only overlap."""
    out = []
    for pa, ra in ta["paths"].items():
        for pb, rb in tb["paths"].items():
            if not overlap(pa, pb):
                continue
            harmless = pa == pb and not ra and not rb and any(fnmatch.fnmatch(pa, g) for g in append_only)
            if not harmless:
                out.append(pa if pa == pb else f"{pa} / {pb}")
    return out


def main():
    tasks, append_only, problems = parse(FILES)
    for tid, t in tasks.items():
        for n in t["needs"]:
            if n not in tasks:
                problems.append(f"{tid}: needs unknown task {n}")
            elif tasks[n]["wave"] >= t["wave"]:
                problems.append(f"{tid} (wave {t['wave']}): needs {n} from wave {tasks[n]['wave']}, not an earlier one")
    state, ancestors = {}, {}

    def visit(tid, stack):
        if state.get(tid) == 2:
            return ancestors[tid]
        if state.get(tid) == 1:
            cycle = stack[stack.index(tid):] + [tid]
            problems.append("dependency cycle: " + " -> ".join(cycle))
            return set()
        state[tid] = 1
        found = set()
        for n in tasks[tid]["needs"]:
            if n in tasks:
                found |= {n} | visit(n, stack + [tid])
        state[tid], ancestors[tid] = 2, found
        return found

    for tid in tasks:
        visit(tid, [])
    by_wave = {}
    for tid, t in tasks.items():
        by_wave.setdefault(t["wave"], []).append(tid)
    for wave, members in sorted(by_wave.items()):
        if wave == 0:
            continue
        for a, b in combinations(sorted(members), 2):
            for p in shared(tasks[a], tasks[b], append_only):
                problems.append(f"wave {wave}: {a} and {b} both touch {p}")
    for a, b in combinations(sorted(tasks), 2):
        ta, tb = tasks[a], tasks[b]
        if ta["wave"] == tb["wave"] or 0 in (ta["wave"], tb["wave"]):
            continue
        early, late = (a, b) if ta["wave"] < tb["wave"] else (b, a)
        if early not in ancestors.get(late, set()):
            for p in shared(tasks[early], tasks[late], append_only):
                problems.append(f"{late} touches {p} after {early} (wave {tasks[early]['wave']}) but does not depend on it")
    counts = ", ".join(f"{w}: {len(m)}" for w, m in sorted(by_wave.items()))
    models = {}
    for t in tasks.values():
        if t["wave"] > 0:
            models[t["model"]] = models.get(t["model"], 0) + 1
    print(f"{len(tasks)} tasks in {len(FILES)} file(s); per wave {counts}; models {dict(sorted(models.items()))}; "
          f"{len(append_only)} append-only points")
    if problems:
        print("PROBLEMS")
        print("\n".join(" - " + p for p in sorted(set(problems))))
        sys.exit(1)
    print("OK: ids known, no cycle, every need in an earlier wave, no file shared within a wave outside the "
          "append-only points, and every later toucher of a file depends on the earlier one")


if __name__ == "__main__":
    main()
