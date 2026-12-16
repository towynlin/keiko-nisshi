#!/usr/bin/env python3
"""Repo rule on top of OKF: every concept and subdirectory is listed in its directory's index.md."""
import re
import sys
from pathlib import Path

LINK = re.compile(r"\]\(([^)#\s]+)")


def is_concept(p: Path) -> bool:
    t = p.read_text(encoding="utf-8")
    return t.startswith("---\n") and re.search(r"^type:\s*\S", t.split("\n---", 1)[0], re.M) is not None


def main(root: Path) -> int:
    bad = 0
    for d in [root, *sorted(p for p in root.rglob("*") if p.is_dir() and not p.name.startswith("."))]:
        want = {p.name for p in d.glob("*.md") if p.name not in ("index.md", "log.md") and is_concept(p)}
        want |= {p.name + "/" for p in d.iterdir() if p.is_dir() and any(p.rglob("*.md"))}
        if not want:
            continue
        index = d / "index.md"
        have = set(LINK.findall(index.read_text(encoding="utf-8"))) if index.exists() else set()
        for name in sorted(want - have):
            print(f"{index.relative_to(root.parent)}: missing entry for {name}")
            bad += 1
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1] if len(sys.argv) > 1 else "docs")))
