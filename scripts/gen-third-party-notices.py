#!/usr/bin/env python3
"""Third-party Rust dependency inventory for release notices (issue 47).

    scripts/gen-third-party-notices.py           # rewrite docs/THIRD-PARTY-RUST.md
    scripts/gen-third-party-notices.py --check   # exit 1 if the committed file is stale

The inventory is built from `cargo metadata --format-version 1 --locked
--offline`, i.e. the resolved dependency graph pinned by Cargo.lock. It is
offline, deterministic and uses only the Python standard library: no crate is
downloaded, no network call is made, and the output never contains local file
paths (only crate name, version, license, license-file, repository and
source). A `license-file` is reduced to a path relative to its package root
(or its basename) and the rendered text is rejected if it contains a local
absolute path prefix such as /Users/, /Volumes/ or /home/.

Packages whose manifest declares no `license` field are recorded as
NOASSERTION and listed in the summary (as is any missing repository); a
declared `license-file` is shown in its own column. This is a metadata
inventory, not a legal opinion; the license texts still have to be shipped
with the packages and reviewed before release.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
from collections import Counter
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "docs/THIRD-PARTY-RUST.md"
METADATA_CMD = ["cargo", "metadata", "--format-version", "1", "--locked", "--offline"]

# Tokens that indicate a copyleft/weak-copyleft term anywhere in the
# expression (even when an OR alternative is permissive): listed for review.
COPYLEFT_RE = re.compile(r"^(?:A?GPL|LGPL|MPL)", re.IGNORECASE)
# Local absolute path prefixes that must never reach the generated file.
LOCAL_PATH_RE = re.compile(r"(?<![\w.-])/(?:Users|Volumes|home)/")


def version_key(version: str) -> tuple:
    """Sort 0.9.0 before 0.10.0; non-numeric parts fall back to string order."""
    parts = []
    for piece in version.split("."):
        parts.append((0, int(piece)) if piece.isdigit() else (1, piece))
    return tuple(parts)


def load_metadata() -> dict:
    try:
        proc = subprocess.run(
            METADATA_CMD,
            cwd=ROOT,
            capture_output=True,
            text=True,
            encoding="utf-8",
            check=False,
        )
    except FileNotFoundError:
        print("gen-third-party-notices: cargo not found in PATH", file=sys.stderr)
        raise SystemExit(2)
    if proc.returncode != 0:
        detail = (proc.stderr or "").strip().splitlines()
        tail = detail[-1] if detail else f"exit {proc.returncode}"
        print(f"gen-third-party-notices: cargo metadata failed: {tail}", file=sys.stderr)
        raise SystemExit(2)
    try:
        return json.loads(proc.stdout)
    except json.JSONDecodeError as err:
        print(f"gen-third-party-notices: invalid cargo metadata JSON: {err}", file=sys.stderr)
        raise SystemExit(2)


def safe_license_file(value: str | None, manifest_path: str | None) -> str:
    """Relative path inside the package (or basename); never an absolute path."""
    if not value:
        return "—"
    raw = str(value).replace("\\", "/")
    is_abs = raw.startswith("/") or re.match(r"^[A-Za-z]:/", raw) is not None
    if is_abs:
        if manifest_path:
            pkg_dir = str(PurePosixPath(str(manifest_path).replace("\\", "/")).parent)
            prefix = pkg_dir.rstrip("/") + "/"
            if raw.startswith(prefix):
                raw = raw[len(prefix):]
            else:
                raw = PurePosixPath(raw).name
        else:
            raw = PurePosixPath(raw).name
    parts = [part for part in PurePosixPath(raw).parts if part not in ("", ".")]
    if not parts or any(part == ".." for part in parts):
        raw = PurePosixPath(str(value).replace("\\", "/")).name or "license-file"
    else:
        raw = "/".join(parts)
    if not raw or raw.startswith("/") or re.match(r"^[A-Za-z]:", raw):
        raw = PurePosixPath(str(value).replace("\\", "/")).name or "license-file"
    return raw


def source_label(source: str) -> str:
    if source.startswith("registry+https://github.com/rust-lang/crates.io-index"):
        return "crates.io"
    return source


def record(pkg: dict) -> dict:
    license_expr = pkg.get("license")
    license_file = safe_license_file(pkg.get("license_file"), pkg.get("manifest_path"))
    source = pkg.get("source") or "workspace"
    return {
        "name": pkg["name"],
        "version": pkg["version"],
        "license": license_expr if license_expr else "NOASSERTION",
        "license_file": license_file,
        "repository": pkg.get("repository") or "—",
        "source": source,
        "source_label": source_label(source),
    }


def sort_key(rec: dict) -> tuple:
    return (rec["name"].casefold(), rec["name"], version_key(rec["version"]))


def license_tokens(expression: str) -> list[str]:
    tokens = []
    for token in re.split(r"\s+(?:OR|AND)\s+|/", expression):
        token = token.strip().strip("()").strip()
        if token:
            tokens.append(token)
    return tokens


def cell(value: str) -> str:
    return str(value).replace("|", "\\|")


def render(metadata: dict) -> str:
    workspace_ids = set(metadata.get("workspace_members", []))
    third_party = []
    members = []
    for pkg in metadata["packages"]:
        (members if pkg["id"] in workspace_ids else third_party).append(record(pkg))
    third_party.sort(key=sort_key)
    members.sort(key=sort_key)

    versions = sorted({m["version"] for m in members})
    version_label = ", ".join(versions) if versions else "unknown"
    noassertion = [r for r in third_party if r["license"] == "NOASSERTION"]
    with_license_file = [r for r in third_party if r["license_file"] != "—"]
    missing_repo = [r for r in third_party if r["repository"] == "—"]
    workspaces_noassertion = [r for r in members if r["license"] == "NOASSERTION"]

    expressions = Counter(r["license"] for r in third_party)
    tokens = Counter()
    for r in third_party:
        if r["license"] == "NOASSERTION":
            continue
        tokens.update(license_tokens(r["license"]))
    copyleft = []
    for r in third_party:
        if r["license"] == "NOASSERTION":
            continue
        flagged = [t for t in license_tokens(r["license"]) if COPYLEFT_RE.match(t)]
        if flagged:
            copyleft.append((r, sorted(set(flagged))))
    copyleft.sort(key=lambda item: sort_key(item[0]))

    lines: list[str] = []
    add = lines.append
    add("# Third-party Rust dependencies")
    add("")
    add("<!-- Generated by scripts/gen-third-party-notices.py; do not edit by hand. -->")
    add("")
    add("This file is the third-party Rust dependency inventory for editroom-rs")
    add(f"(workspace version {version_label}). It is generated from")
    add("`cargo metadata --format-version 1 --locked --offline` — the resolved")
    add("dependency graph pinned by `Cargo.lock` — without downloading any crate.")
    add("The output contains no local paths.")
    add("")
    add("Regenerate with `scripts/gen-third-party-notices.py`; the `--check` mode")
    add("fails when this file is stale. License expressions are reproduced as")
    add("declared in each package manifest; this is an attribution inventory, not a")
    add("legal opinion (full license texts and release legal review are tracked in")
    add("`docs/RELEASE.md` and issue 47).")
    add("")
    add("## Summary")
    add("")
    add(f"- Resolved packages: {len(third_party) + len(members)}")
    add(f"- Third-party packages (registry): {len(third_party)}")
    add(f"- Workspace members (first-party, not third-party): {len(members)}")
    add(f"- Packages with `license` metadata: {len(third_party) - len(noassertion)} / {len(third_party)}")
    add(f"- Packages with `NOASSERTION` (no `license` field): {len(noassertion)}")
    if noassertion:
        for r in noassertion:
            add(f"  - `{r['name']}` {r['version']}")
    else:
        add("  - none")
    add(f"- Packages declaring a `license-file`: {len(with_license_file)}")
    add(f"- Third-party packages missing `repository`: {len(missing_repo)}")
    if missing_repo:
        for r in missing_repo:
            add(f"  - `{r['name']}` {r['version']} (license {r['license']})")
    else:
        add("  - none")
    add(f"- Workspace members with `NOASSERTION`: {len(workspaces_noassertion)}")
    sources = Counter(r["source"] for r in third_party)
    add("- Third-party sources:")
    for src, count in sorted(sources.items(), key=lambda kv: (-kv[1], kv[0])):
        add(f"  - `{src}` ({source_label(src)}): {count}")
    add("")
    add("## License expression distribution (third-party)")
    add("")
    add("| License expression | Packages |")
    add("| --- | ---: |")
    for expr, count in sorted(expressions.items(), key=lambda kv: (-kv[1], kv[0])):
        add(f"| {cell(expr)} | {count} |")
    add("")
    add("### License token occurrence")
    add("")
    add("Tokens are split on `OR`, `AND` and `/`; a package counts once per token.")
    add("")
    add("| License token | Packages |")
    add("| --- | ---: |")
    for token, count in sorted(tokens.items(), key=lambda kv: (-kv[1], kv[0])):
        add(f"| {cell(token)} | {count} |")
    add("")
    add("### Copyleft / weak-copyleft terms present")
    add("")
    if copyleft:
        add("These packages mention a GPL/LGPL/MPL term in their declared expression;")
        add("several are `OR` alternatives to permissive licenses. Review before release.")
        add("")
        add("| Crate | Version | License expression | Flagged terms |")
        add("| --- | --- | --- | --- |")
        for r, flagged in copyleft:
            add(
                f"| {cell(r['name'])} | {cell(r['version'])} | {cell(r['license'])} "
                f"| {cell(', '.join(flagged))} |"
            )
    else:
        add("None.")
    add("")
    add("## Third-party packages")
    add("")
    add("| Crate | Version | License | License file | Repository | Source |")
    add("| --- | --- | --- | --- | --- | --- |")
    for r in third_party:
        add(
            f"| {cell(r['name'])} | {cell(r['version'])} | {cell(r['license'])} "
            f"| {cell(r['license_file'])} | {cell(r['repository'])} "
            f"| {cell(r['source_label'])} |"
        )
    add("")
    add("## Workspace members (first-party)")
    add("")
    add("| Crate | Version | License | License file | Repository |")
    add("| --- | --- | --- | --- | --- |")
    for r in members:
        add(
            f"| {cell(r['name'])} | {cell(r['version'])} | {cell(r['license'])} "
            f"| {cell(r['license_file'])} | {cell(r['repository'])} |"
        )
    add("")
    return "\n".join(lines)


def main(argv: list[str]) -> int:
    stale_check = "--check" in argv
    unknown = [arg for arg in argv if arg != "--check"]
    if unknown:
        print(f"usage: {Path(sys.argv[0]).name} [--check]", file=sys.stderr)
        return 2
    text = render(load_metadata())
    leaks = sorted(set(LOCAL_PATH_RE.findall(text)))
    if leaks:
        print(
            "gen-third-party-notices: rendered output contains local absolute "
            f"path prefixes ({', '.join(leaks)}); refusing to write",
            file=sys.stderr,
        )
        return 2
    if stale_check:
        if not OUT.exists():
            print(
                f"{OUT.relative_to(ROOT)} is missing: run scripts/gen-third-party-notices.py",
                file=sys.stderr,
            )
            return 1
        current = OUT.read_text(encoding="utf-8")
        if current != text:
            print(
                f"{OUT.relative_to(ROOT)} is stale: run scripts/gen-third-party-notices.py",
                file=sys.stderr,
            )
            return 1
        print(f"{OUT.relative_to(ROOT)} is up to date ({len(text.splitlines())} lines)")
        return 0
    OUT.write_text(text, encoding="utf-8")
    print(f"wrote {OUT.relative_to(ROOT)} ({len(text.splitlines())} lines)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
