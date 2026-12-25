#!/usr/bin/env python3
"""Writes THIRD-PARTY.txt: what is built into the programs, of all three systems, and its licences. Run it after Cargo.lock changed."""
import json
import re
import subprocess
from collections import defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
TARGETS = ["x86_64-unknown-linux-gnu", "aarch64-apple-darwin", "x86_64-pc-windows-gnu"]
FILES = re.compile(r"(licen[sc]e|copying|copyright|notice|ofl|unlicense)", re.I)

packages = {}
for target in TARGETS:
    about = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target], cwd=HERE))
    known, nodes = {p["id"]: p for p in about["packages"]}, {n["id"]: n for n in about["resolve"]["nodes"]}
    root = about["resolve"]["root"]
    todo, done = [root], set()
    while todo:
        if (at := todo.pop()) not in done:
            done.add(at)
            todo += [d["pkg"] for d in nodes[at]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    packages |= {f"{known[i]['name']} {known[i]['version']}": known[i] for i in done - {root}}

texts = defaultdict(list)
for name, package in sorted(packages.items()):
    folder = Path(package["manifest_path"]).parent
    for file in sorted(folder.rglob("*")):
        inside = file.relative_to(folder)
        if file.is_file() and FILES.match(file.name) and file.suffix not in (".rs", ".py", ".toml") and len(inside.parts) < 4:
            texts[file.read_text(errors="replace").strip()].append(name if len(inside.parts) == 1 else f"{name} ({inside})")
for name, file in (("the figure's motion and drawing, ported from @ikijs/engine 0.16.0, and the rigging skill", "IKI-LICENSE"), ("JetBrains Mono", "FONT-LICENSE"), ("the wake word's recognition", "wake/LICENSE")):
    texts[(HERE / "assets" / file).read_text().strip()].append(name)

out = ["Mirror Nikki itself is under the MIT licence, see LICENSE. Built into its programs are the works below, each under its own licence.",
       "The Linux program also contains the GNU C Library (LGPL-2.1-or-later, https://www.gnu.org/software/libc/); to use another version of it,",
       "build the program anew from its source. All programs contain Rust's standard library (MIT OR Apache-2.0, https://www.rust-lang.org).", ""]
out += [f"{name}: {p['license'] or 'see below'}{', ' + p['repository'] if p['repository'] else ''}" for name, p in sorted(packages.items())]
for text, names in texts.items():
    out += ["", "=" * 100, "For " + ", ".join(names), "=" * 100, "", text]
(HERE / "THIRD-PARTY.txt").write_text("\n".join(out) + "\n")
print(f"{len(packages)} packages, {len(texts)} texts")
