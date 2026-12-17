#!/usr/bin/env python3
"""Duplicate-implementation ledger and ratchet (AGENTS.md §8).

File-level near-duplicate detection for the repository's own source files,
with zero dependencies and offline. Similarity is the Jaccard index of the
sets of normalised code lines (comments and blank lines removed), so two
files count as near-duplicates at 0.80 or more.

    scripts/dup-ledger.py --check     exit 1 on an unlisted pair or a stale row
    scripts/dup-ledger.py --selftest  prove the checker catches a new duplicate
    scripts/dup-ledger.py             list every pair above the threshold

The ledger is docs/DUPLICATES.tsv: `path_a<TAB>path_b<TAB>keep<TAB>why`.
A row is valid while the pair is still a near-duplicate and both files exist.

Tuning (do not loosen to hide a real duplicate): THRESHOLD is the Jaccard
index, MIN_LINES skips files too small to mean anything, and ROOTS limits the
scan to first-party code.
"""

from __future__ import annotations

import itertools
import sys
from pathlib import Path

THRESHOLD = 0.80
MIN_LINES = 12
ROOTS = ("crates", "spikes", "scripts")
SUFFIXES = {".rs", ".py", ".sh"}
LEDGER = Path("docs/DUPLICATES.tsv")


def normalise(path: Path) -> set[str]:
    """Code lines of `path`, without comments, blank lines or indentation."""
    lines: set[str] = set()
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("//") or line.startswith("#") or line.startswith("/*"):
            continue
        lines.add(line)
    return lines


def similarity(a: set[str], b: set[str]) -> float:
    union = len(a | b)
    return len(a & b) / union if union else 0.0


def sources(repo: Path) -> list[tuple[Path, set[str]]]:
    found = []
    for root in ROOTS:
        for path in sorted((repo / root).rglob("*")):
            if path.suffix not in SUFFIXES or ".media" in path.parts or "results" in path.parts:
                continue
            lines = normalise(path)
            if len(lines) >= MIN_LINES:
                found.append((path.relative_to(repo), lines))
    return found


def pairs(repo: Path) -> list[tuple[str, str, float]]:
    out = []
    for (path_a, a), (path_b, b) in itertools.combinations(sources(repo), 2):
        score = similarity(a, b)
        if score >= THRESHOLD:
            out.append((path_a.as_posix(), path_b.as_posix(), score))
    return sorted(out)


def ledger_rows(repo: Path) -> set[tuple[str, str]]:
    if not (repo / LEDGER).exists():
        return set()
    rows = set()
    for line in (repo / LEDGER).read_text(encoding="utf-8").splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        path_a, path_b = line.split("\t")[:2]
        rows.add(tuple(sorted((path_a, path_b))))
    return rows


def check(repo: Path) -> int:
    found = {tuple(sorted((a, b))): score for a, b, score in pairs(repo)}
    listed = ledger_rows(repo)
    status = 0
    for pair in sorted(found.keys() - listed):
        print(f"UNLISTED duplicate: {pair[0]} ~ {pair[1]} ({found[pair]:.2f}); add a row to {LEDGER} with a division-of-labour note")
        status = 1
    for pair in sorted(listed - found.keys()):
        print(f"STALE ledger row: {pair[0]} ~ {pair[1]} is no longer a near-duplicate; remove the row")
        status = 1
    if status == 0:
        print(f"no unlisted duplicates, {len(listed)} ledger row(s) valid ({len(found)} pair(s) above {THRESHOLD})")
    return status


def selftest(repo: Path) -> int:
    """A planted copy of a real file must be flagged; a different file must not."""
    import tempfile

    victim = next(path for path, _ in sources(repo))
    with tempfile.TemporaryDirectory() as tmp:
        sandbox = Path(tmp)
        copy_dir = sandbox / victim.parent
        copy_dir.mkdir(parents=True)
        original = (repo / victim).read_text(encoding="utf-8")
        (sandbox / victim).write_text(original, encoding="utf-8")
        (copy_dir / "planted_copy.rs").write_text(original, encoding="utf-8")
        (sandbox / LEDGER).parent.mkdir(parents=True)
        (sandbox / LEDGER).write_text("", encoding="utf-8")
        if check(sandbox) == 0:
            print("selftest FAILED: a planted duplicate was not flagged")
            return 1
        (copy_dir / "planted_copy.rs").unlink()
        if check(sandbox) != 0:
            print("selftest FAILED: a lone file was flagged")
            return 1
    print("selftest ok")
    return 0


def main(argv: list[str]) -> int:
    repo = Path(__file__).resolve().parent.parent
    if "--selftest" in argv:
        return selftest(repo)
    if "--check" in argv:
        return check(repo)
    for a, b, score in pairs(repo):
        print(f"{score:.2f}  {a}  {b}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
