#!/usr/bin/env python3
"""Checks the task files of docs/plans/P1-conversation: waves, needs and file ownership.

Usage: python3 docs/plans/P1-conversation-check.py [task files...]   (defaults to the two P1-conversation-tasks files)

Rules checked:
1. every task has a wave, owns at least one path, and only needs tasks of earlier waves;
2. no path is owned by two tasks of the same wave (a directory path ending in "/" owns everything below it);
3. waves 3 and later never own a frozen shared file (skeleton files, manifests, test support);
4. every source, style or test-support file owned from wave 3 on exists in the repository or is named in CV-07 or CV-08,
   which create the empty slots.
"""
import os
import re
import subprocess
import sys
from itertools import combinations

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = subprocess.run(["git", "rev-parse", "--show-toplevel"], cwd=HERE, capture_output=True, text=True).stdout.strip()
FILES = sys.argv[1:] or [os.path.join(HERE, f"P1-conversation-tasks-{n}.md") for n in (1, 2)]
FROZEN = {
    "crates/dirigent-server/src/lib.rs", "crates/dirigent-server/src/app.rs", "crates/dirigent-server/src/hooks.rs",
    "crates/dirigent-server/src/prompt.rs", "crates/dirigent-server/src/api.rs", "crates/dirigent-ui/src/app.rs",
    "crates/dirigent-ui/src/state.rs", "crates/dirigent-ui/src/main.rs", "crates/dirigent-ui/src/api.rs",
    "crates/dirigent-ui/src/socket.rs", "crates/dirigent-ui/src/items.rs", "crates/dirigent-ui/src/transcript.rs",
    "crates/dirigent-ui/index.html", "crates/dirigent-ui/style/main.css", "crates/dirigent-ui/Cargo.toml",
    "crates/dirigent-server/tests/support/", "Cargo.toml", "Cargo.lock", "crates/dirigent-server/Cargo.toml",
}
LAST_WAVE_MAY_TOUCH_MANIFESTS = "CV-28"


def clash(a, b):
    """True if two owned paths overlap."""
    return a == b or (a.endswith("/") and b.startswith(a)) or (b.endswith("/") and a.startswith(b))


def parse(files):
    tasks, text, wave, current = {}, {}, None, None
    for path in files:
        for line in open(path, encoding="utf-8"):
            m = re.match(r"## Wave (\d)", line)
            if m:
                wave = int(m.group(1))
                continue
            m = re.match(r"### (CV-\d+) (.+) \((S|M|L)\)", line)
            if m:
                current = m.group(1)
                tasks[current] = {"title": m.group(2), "size": m.group(3), "wave": wave, "needs": [], "owns": [], "fix": []}
                text[current] = ""
                continue
            if current:
                text[current] += line
            if current and line.startswith("**Needs:**"):
                needs_part, _, owns_part = line.partition("**Owns:**")
                task = tasks[current]
                task["all"] = "every other task" in needs_part
                task["needs"] = re.findall(r"CV-\d+", needs_part)
                owns, _, fix = owns_part.partition("fix sites")
                task["owns"] = re.findall(r"`([^`]+)`", owns)
                task["fix"] = re.findall(r"`([^`]+)`", fix)
    return tasks, text


def main():
    tasks, text = parse(FILES)
    ids = sorted(tasks, key=lambda x: int(x.split("-")[1]))
    problems = []
    tracked = set(subprocess.run(["git", "ls-files"], cwd=ROOT, capture_output=True, text=True).stdout.split())
    slots = {os.path.basename(n) for n in re.findall(r"`([^`\s]+\.rs)`", text.get("CV-07", "") + text.get("CV-08", ""))}
    css_slots = text.get("CV-08", "")
    for t in ids:
        info = tasks[t]
        if info["wave"] is None or not info["owns"]:
            problems.append(f"{t}: missing wave or Owns")
        for n in info["needs"]:
            if n not in tasks or tasks[n]["wave"] >= info["wave"]:
                problems.append(f"{t}: needs {n}, which is unknown or not in an earlier wave")
        if info["all"] and any(o != t and tasks[o]["wave"] >= info["wave"] for o in ids):
            problems.append(f"{t}: needs every task but some are not earlier")
        for f in info["owns"] + info["fix"]:
            if info["wave"] >= 3 and t != LAST_WAVE_MAY_TOUCH_MANIFESTS and any(clash(f, z) for z in FROZEN):
                problems.append(f"{t}: owns frozen file {f}")
            if info["wave"] >= 3 and f.startswith(("crates/dirigent-server/src/", "crates/dirigent-ui/src/", "crates/dirigent-ui/style/")):
                stem = os.path.splitext(os.path.basename(f))[0]
                if f not in tracked and os.path.basename(f) not in slots and not (f.endswith(".css") and stem in css_slots):
                    problems.append(f"{t}: {f} is neither in the repository nor created by CV-07 or CV-08")
    by_wave = {}
    for t in ids:
        by_wave.setdefault(tasks[t]["wave"], []).append(t)
    for wave, members in sorted(by_wave.items()):
        for a, b in combinations(members, 2):
            for fa in tasks[a]["owns"] + tasks[a]["fix"]:
                for fb in tasks[b]["owns"] + tasks[b]["fix"]:
                    if clash(fa, fb):
                        problems.append(f"wave {wave}: {a} and {b} both touch {fa} and {fb}")
    sizes = {}
    for t in ids:
        sizes[tasks[t]["size"]] = sizes.get(tasks[t]["size"], 0) + 1
    print(f"{len(tasks)} tasks; per wave " + ", ".join(f"{w}: {len(m)}" for w, m in sorted(by_wave.items())) + f"; sizes {sizes}")
    if problems:
        print("PROBLEMS")
        print("\n".join(" - " + p for p in problems))
        sys.exit(1)
    print("OK: no path is owned twice within a wave; every need is in an earlier wave; frozen files are untouched after wave 2")


if __name__ == "__main__":
    main()
