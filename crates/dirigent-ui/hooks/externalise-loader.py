#!/usr/bin/env python3
"""Trunk post_build hook: moves the inline loader script out of index.html into a same-origin file.

Why: the server sends `script-src 'self' 'wasm-unsafe-eval'` (crates/dirigent-server/src/security.rs, no
'unsafe-inline'). Trunk 0.22 writes the loader as an inline <script type="module"> block, which that policy refuses, so
the page stayed blank. Loosening the policy is the wrong fix: the loader moves into `/loader-<hash>.js` instead.

Runs with TRUNK_STAGING_DIR set. Fails the build when the expected inline block is not found exactly once, so a trunk
upgrade that changes the output cannot silently ship a blank page.
"""
import hashlib
import os
import re
import sys

staging = os.environ.get("TRUNK_STAGING_DIR")
if not staging:
    sys.exit("TRUNK_STAGING_DIR is not set: this script runs as a trunk hook")
index = os.path.join(staging, "index.html")
html = open(index, encoding="utf-8").read()

blocks = list(re.finditer(r'<script type="module">(.*?)</script>', html, re.S))
if len(blocks) != 1:
    sys.exit(f"expected exactly one inline module script in index.html, found {len(blocks)}")
code = blocks[0].group(1).strip() + "\n"
if "import init" not in code:
    sys.exit("the inline script is not the trunk loader")

name = "loader-" + hashlib.sha256(code.encode()).hexdigest()[:16] + ".js"
with open(os.path.join(staging, name), "w", encoding="utf-8") as out:
    out.write(code)
html = html[: blocks[0].start()] + f'<script type="module" src="/{name}"></script>' + html[blocks[0].end():]
open(index, "w", encoding="utf-8").write(html)
print(f"loader moved to /{name} ({len(code)} bytes); no inline script left")
