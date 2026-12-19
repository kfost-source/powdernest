"""Writes THIRD-PARTY.md: every crate linked into the shipped programs, with its licence.

Run from the repository root:  python tools/third_party.py
"""
import json
import subprocess
import sys

meta = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", "x86_64-pc-windows-gnu"], capture_output=True, text=True, check=True).stdout)
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
roots = [p["id"] for p in meta["packages"] if p["name"] in ("pn-app", "pn-cli")]
seen, stack = set(), list(roots)
while stack:
    i = stack.pop()
    if i in seen:
        continue
    seen.add(i)
    for dep in nodes[i]["deps"]:
        # normal and build dependencies end up in, or shape, the binaries; skip dev-only ones
        if any(k["kind"] in (None, "build") for k in dep["dep_kinds"]):
            stack.append(dep["pkg"])
rows = sorted(((packages[i]["name"].lower(), packages[i]["version"], packages[i]) for i in seen if not packages[i]["name"].startswith("pn-")), key=lambda r: (r[0], r[1]))
lines = [
    "# Third-party software",
    "",
    "PowderNest links the following open-source Rust crates. Each is used under the licence shown;",
    "where a crate offers a choice (\"OR\"), PowderNest uses it under the MIT licence or, failing that, the Apache-2.0 licence.",
    "The full licence texts are available from each crate's repository.",
    "",
    "| Crate | Version | Licence | Repository |",
    "|---|---|---|---|",
]
for _, _, p in rows:
    lines.append(f"| {p['name']} | {p['version']} | {p.get('license') or 'see repository'} | {p.get('repository') or ''} |")
lines += ["", f"{len(rows)} crates.", ""]
open("THIRD-PARTY.md", "w", encoding="utf-8", newline="\n").write("\n".join(lines))
print(f"wrote THIRD-PARTY.md with {len(rows)} crates", file=sys.stderr)
licences = sorted({(p.get("license") or "unknown") for _, _, p in rows})
print("licences in use:", "; ".join(licences), file=sys.stderr)
