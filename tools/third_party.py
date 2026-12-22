"""Writes THIRD-PARTY.md: every crate linked into the shipped programs, with its licence.

Run from the repository root:  python tools/third_party.py
"""
import json
import subprocess
import sys

TARGETS = [
    ("Windows", ["x86_64-pc-windows-gnu"]),
    ("Linux", ["x86_64-unknown-linux-gnu"]),
    ("macOS", ["aarch64-apple-darwin", "x86_64-apple-darwin"]),
]


def cargo(*args):
    return subprocess.run(["cargo", *args, "--locked"], capture_output=True, text=True, encoding="utf-8", check=True).stdout


meta = json.loads(cargo("metadata", "--format-version", "1"))
packages = {(p["name"], p["version"]): p for p in meta["packages"]}


def linked(target):
    """The packages that end up in, or shape, the shipped programs on one target.

    `cargo tree` applies the features of that target only; the graph in
    `cargo metadata` merges the features of all targets and lists too much.
    """
    out = cargo("tree", "--target", target, "-p", "pn-app", "-p", "pn-cli", "-e", "normal,build", "--prefix", "none", "--format", "{p}")
    keys = {(f[0], f[1].lstrip("v")) for f in (line.split() for line in out.splitlines()) if len(f) >= 2}
    return {(name.lower(), version): packages[(name, version)] for name, version in keys if not name.startswith("pn-")}


found, where = {}, {}
for system, targets in TARGETS:
    for target in targets:
        for key, package in linked(target).items():
            found[key] = package
            if system not in where.setdefault(key, []):
                where[key].append(system)
rows = [(key[0], key[1], found[key]) for key in sorted(found)]
lines = [
    "# Third-party software",
    "",
    "PowderNest links the following open-source Rust crates. Each is used under the licence shown;",
    "where a crate offers a choice (\"OR\"), PowderNest uses it under the MIT licence or, failing that, the Apache-2.0 licence.",
    "The full licence texts are available from each crate's repository.",
    "",
    "| Crate | Version | Licence | Used on | Repository |",
    "|---|---|---|---|---|",
]
for name, version, p in rows:
    systems = where[(name, version)]
    used = "all" if len(systems) == len(TARGETS) else ", ".join(systems)
    lines.append(f"| {p['name']} | {p['version']} | {p.get('license') or 'see repository'} | {used} | {p.get('repository') or ''} |")
lines += ["", f"{len(rows)} crates.", ""]
open("THIRD-PARTY.md", "w", encoding="utf-8", newline="\n").write("\n".join(lines))
print(f"wrote THIRD-PARTY.md with {len(rows)} crates", file=sys.stderr)
licences = sorted({(p.get("license") or "unknown") for _, _, p in rows})
print("licences in use:", "; ".join(licences), file=sys.stderr)
