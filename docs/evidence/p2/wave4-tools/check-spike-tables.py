#!/usr/bin/env python3
"""Checks (or prints) the spike tables in the two spike READMEs against the
logs they come from — nothing in the READMEs' tables is typed by hand.

Sources
  locked session (2026-12-18): docs/evidence/spike-a-run.log,
      docs/evidence/spike-b-run.log           (run_all.sh stdout + full reports)
  unlocked session (2026-12-19, wave3-onscreen):
      docs/evidence/p2/wave3-onscreen/logs/spike-a/{run_all.out.txt,spike-a-*.log}
      docs/evidence/p2/wave3-onscreen/logs/spike-b/{run_all.out.txt,spike-b-*.log}
  built-in speaker follow-up (2026-12-20, wave4-avsync-builtin):
      docs/evidence/p2/wave4-avsync-builtin/spike-b-live-builtin.log
  unlocked session rerun (2026-12-21, unlocked11; issue 22 residual):
      docs/evidence/p2/unlocked11/logs/spike-b-live-r1..r5.log
  software-decode on-screen realtime 60 s (2026-12-21, unlocked11):
      docs/evidence/p2/unlocked11/logs/spike-a-soft-live-*.log

    python3 docs/evidence/p2/wave4-tools/check-spike-tables.py          # verify, exit 0/1
    python3 docs/evidence/p2/wave4-tools/check-spike-tables.py --print  # print the generated rows
"""
from __future__ import annotations

import glob
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[4]


def table_rows(path: Path) -> list[list[str]]:
    """The `RESULT_ROW a|b|c` lines of a run_all output (first block only)."""
    rows = []
    for line in path.read_text().splitlines():
        if line.startswith("===== full reports"):
            break
        if line.startswith("RESULT_ROW "):
            rows.append(line[len("RESULT_ROW "):].split("|"))
    return rows


def json_rows(path: Path) -> dict[tuple[str, str], dict]:
    out = {}
    for line in path.read_text().splitlines():
        if line.startswith("RESULT_JSON "):
            item = json.loads(line[len("RESULT_JSON "):])
            out[(item["label"], item["mode"])] = item
    return out


def code_blocks(readme: Path) -> list[list[str]]:
    text = readme.read_text()
    blocks = re.findall(r"```text\n(.*?)\n```", text, flags=re.S)
    return [block.splitlines() for block in blocks]


def markdown_tables(readme: Path) -> list[list[list[str]]]:
    """Pipe tables in the README: header cells, then one list of cells per
    data row (the `| --- |` separator is dropped)."""
    tables, current = [], []
    for line in readme.read_text().splitlines():
        stripped = line.strip()
        if stripped.startswith("|") and stripped.endswith("|"):
            cells = [cell.strip() for cell in stripped.strip("|").split("|")]
            if all(set(cell) <= set("-: ") for cell in cells):
                continue
            current.append(cells)
        else:
            if current:
                tables.append(current)
            current = []
    if current:
        tables.append(current)
    return tables


def tokens(line: str) -> list[str]:
    """Whitespace-separated cells of a run_all line; `exit 2` stays one cell."""
    return line.replace("exit 2", "exit_2").split()


def check_table(label: str, readme: Path, header: list[str], rows: list[list[str]],
                expected: list[list[str]], problems: list[str]) -> list[str]:
    """Finds a table whose header matches `header` — a ```text block copied
    from run_all (header cells are just words) or a markdown pipe table — and
    compares its data rows with `expected` cell by cell. Several tables in a
    README can share a header (locked and unlocked rounds); any one of them
    holding exactly the expected rows counts."""
    want = [[cell.replace("exit 2", "exit_2") for cell in row] for row in expected]
    candidates: list[list[list[str]]] = []
    if len(header) > 3:
        for block in code_blocks(readme):
            if block and tokens(block[0]) == header:
                candidates.append([tokens(line) for line in block[1:]])
    for table in markdown_tables(readme):
        if table[0] == header:
            candidates.append(table[1:])
    if not candidates:
        problems.append(f"{label}: no table with header {header!r} in {readme}")
        return []
    if any(got == want for got in candidates):
        return rows
    # Report the candidate with the most rows in common against the log.
    got = max(candidates, key=lambda c: sum(1 for a, b in zip(c, want) if a == b))
    problems.append(f"{label}: table rows in {readme} differ from the log")
    for a, b in zip(got, want):
        if a != b:
            problems.append(f"  readme: {a}\n  log:    {b}")
    if len(got) != len(want):
        problems.append(f"  readme has {len(got)} rows, the log {len(want)}")
    return []


def fixed(value: str, width: int, decimals: bool = False) -> str:
    return value


def spike_a(problems: list[str], show: bool) -> None:
    readme = ROOT / "spikes/a-video-to-gpui/README.md"
    locked = table_rows(ROOT / "docs/evidence/spike-a-run.log")
    base = ROOT / "docs/evidence/p2/wave3-onscreen/logs/spike-a"
    unlocked = table_rows(base / "run_all.out.txt")
    details = json_rows(next(base.glob("spike-a-*.log")))
    header = "clip mode pace fps cpu% dec-thr% cpu/f ms sws pack paint frame render".split()

    def fmt(row: list[str]) -> list[str]:
        # The README tables are the run_all output columns, verbatim.
        return row

    if show:
        print("== spike A locked (RESULT_ROW order) ==")
        for row in locked:
            print("| " + " | ".join(row) + " |")
        print("== spike A unlocked live ==")
        for row in [r for r in unlocked if r[1] in ("realtime", "max", "upload")]:
            print("| " + " | ".join(row) + " |")
    # Locked table: the README's locked block holds exactly the RESULT_ROW rows.
    check_table("spike-a locked", readme, header, [], [fmt(r) for r in locked], problems)
    live = [r for r in unlocked if r[1] in ("realtime", "max", "upload")]
    check_table("spike-a unlocked live", readme, header, [], [fmt(r) for r in live], problems)

    # Detail table for the live rows (columns the run_all table does not show).
    detail_header = ["片源", "模式", "shown", "received", "dropped",
                     "lateness p50 / p95 / max (ms)", "首帧 ms"]
    want = []
    for row in live:
        j = details[(row[0], row[1])]
        late = j["lateness_ms"]
        # Every live run must have been on screen: active ratio 1 and 60 Hz.
        assert j["window_active_ratio"] == 1.0 and j["refresh_hz"] == 60.0, row[:2]
        lateness = (f"{late['p50']:.1f} / {late['p95']:.1f} / {late['max']:.1f}"
                    if row[1] == "realtime" else "–")
        want.append([row[0], row[1], str(j["shown"]), str(j["received"]), str(j["dropped"]),
                     lateness, f"{j['first_frame_ms']:.1f}"])
    if show:
        print("== spike A live detail ==")
        for row in want:
            print("| " + " | ".join(row) + " |")
    check_table("spike-a live detail", readme, detail_header, [], want, problems)


def spike_b(problems: list[str], show: bool) -> None:
    readme = ROOT / "spikes/b-audio-sync/README.md"
    locked = table_rows(ROOT / "docs/evidence/spike-b-run.log")
    base = ROOT / "docs/evidence/p2/wave3-onscreen/logs/spike-b"
    unlocked = table_rows(base / "run_all.out.txt")
    details = json_rows(next(base.glob("spike-b-*.log")))
    header = "input mode frames mean p50 p95 p99 max drift latency cb draw render interval offset".split()
    if show:
        print("== spike B locked ==")
        for row in locked:
            print("| " + " | ".join(row) + " |")
        print("== spike B unlocked ==")
        for row in unlocked:
            print("| " + " | ".join(row) + " |")
    check_table("spike-b locked", readme, header, [], locked, problems)
    live = [r for r in unlocked if r[1] == "live"]
    check_table("spike-b unlocked live", readme, header, [], live, problems)
    # The RESULT_JSON of the live row carries the same statistics.
    j = details[("beeps-wav", "live")]
    e = j["sync_error_ms"]
    # run_all prints the raw statistics rounded to two decimals; RESULT_JSON
    # holds them unrounded, so compare with the rounding half-step.
    numeric = {
        "mean": e["mean"],
        "p50": e["abs_p50"],
        "p95": e["abs_p95"],
        "p99": e["abs_p99"],
        "max": e["abs_max"],
        "drift": j["drift_ms"],
        "latency": j["latency_ms"],
        "interval": j["interval_ms"]["p50"],
    }
    row = live[0]
    fields = ["input", "mode", "frames", "mean", "p50", "p95", "p99", "max", "drift",
              "latency", "cb", "draw", "render", "interval", "offset"]
    got = dict(zip(fields, row))
    if got["frames"] != str(j["frames"]):
        problems.append(f"spike-b live RESULT_JSON: frames {got['frames']!r} vs {j['frames']}")
    if got["cb"] != str(j["buffer_frames"]):
        problems.append(f"spike-b live RESULT_JSON: cb {got['cb']!r} vs {j['buffer_frames']}")
    for key, value in numeric.items():
        if abs(float(got[key]) - value) > 0.006:
            problems.append(f"spike-b live RESULT_JSON: {key} table {got[key]} vs json {value}")


def spike_b_builtin(problems: list[str], show: bool) -> None:
    """The built-in-speaker follow-up table in spikes/b-audio-sync/README.md
    against docs/evidence/p2/wave4-avsync-builtin/spike-b-live-builtin.log:
    every cell equals the log's RESULT_ROW (the first column is the input
    fixture name, which the run label `beeps-wav-builtin-live` starts with)
    and the numbers agree with the log's RESULT_JSON within the run_all
    rounding half-step."""
    readme = ROOT / "spikes/b-audio-sync/README.md"
    log = ROOT / "docs/evidence/p2/wave4-avsync-builtin/spike-b-live-builtin.log"
    header = "input mode frames mean p50 p95 p99 max drift latency cb draw render interval offset".split()
    rows = table_rows(log)
    if len(rows) != 1:
        problems.append(f"spike-b builtin: expected one RESULT_ROW in {log}, found {len(rows)}")
        return
    row = rows[0]
    if show:
        print("== spike B builtin (RESULT_ROW order) ==")
        print("| " + " | ".join(row) + " |")
    if len(row) != len(header):
        problems.append(f"spike-b builtin: RESULT_ROW has {len(row)} cells, expected {len(header)}")
        return
    # The README's `input` column names the fixture; the log's run label is
    # the fixture name plus the fixed `-builtin-live` suffix
    # (`beeps-wav-builtin-live` for input `beeps-wav`).
    candidates: list[list[list[str]]] = []
    for block in code_blocks(readme):
        if block and tokens(block[0]) == header:
            candidates.append([tokens(line) for line in block[1:]])
    for table in markdown_tables(readme):
        if table and table[0] == header:
            candidates.append(table[1:])
    matched = False
    best = None
    for table in candidates:
        for got in table:
            if len(got) != len(row):
                continue
            same_tail = got[1:] == row[1:]
            label_ok = got[0] == row[0] or (
                bool(got[0]) and row[0].removesuffix("-builtin-live") == got[0]
            )
            if same_tail and label_ok:
                matched = True
                break
            if best is None:
                best = got
        if matched:
            break
    if not matched:
        problems.append(f"spike-b builtin: table rows in {readme} differ from the log")
        if best is not None:
            for name, a, b in zip(header, best, row):
                if a != b:
                    problems.append(f"  {name}: readme {a!r} vs log {b!r}")
        else:
            problems.append(f"  no {len(header)}-column table with header {header!r} in {readme}")
    # RESULT_JSON must agree with the table's numbers.
    j = json_rows(log).get((row[0], row[1]))
    if j is None:
        problems.append(f"spike-b builtin RESULT_JSON: no entry for {row[0]} {row[1]}")
        return
    got = dict(zip(header, row))
    if got["frames"] != str(j["frames"]):
        problems.append(f"spike-b builtin RESULT_JSON: frames {got['frames']!r} vs {j['frames']}")
    if got["cb"] != str(j["buffer_frames"]):
        problems.append(f"spike-b builtin RESULT_JSON: cb {got['cb']!r} vs {j['buffer_frames']}")
    e = j["sync_error_ms"]
    numeric = {
        "mean": e["mean"],
        "p50": e["abs_p50"],
        "p95": e["abs_p95"],
        "p99": e["abs_p99"],
        "max": e["abs_max"],
        "drift": j["drift_ms"],
        "latency": j["latency_ms"],
        "interval": j["interval_ms"]["p50"],
    }
    for key, value in numeric.items():
        if abs(float(got[key]) - value) > 0.006:
            problems.append(
                f"spike-b builtin RESULT_JSON: {key} table {got[key]} vs json {value}"
            )


def architecture(problems: list[str]) -> None:
    """The on-screen summary table in docs/ARCHITECTURE.md §5, checked cell
    by cell against the unlocked Spike A RESULT_JSON rows."""
    doc = ROOT / "docs/ARCHITECTURE.md"
    base = ROOT / "docs/evidence/p2/wave3-onscreen/logs/spike-a"
    details = json_rows(next(base.glob("spike-a-*.log")))
    labels = {
        "H.264 1080p30": "h264-1080p30",
        "HEVC 1080p30": "hevc-1080p30",
        "H.264 4K30": "h264-4kp30",
        "HEVC 4K30": "hevc-4kp30",
        "合成帧 1080p": "synthetic-1080p",
        "合成帧 4K": "synthetic-4k",
    }
    header = ["Spike A：片源", "模式", "显示帧率", "进程 CPU%", "每帧进程 CPU ms",
              "shown / received / dropped", "lateness p50 / p95 / max ms"]
    row = None
    for table in markdown_tables(doc):
        if table[0] == header:
            rows = table[1:]
            break
    else:
        problems.append("architecture: no on-screen table found in docs/ARCHITECTURE.md")
        return
    seen = set()
    for row in rows:
        label = labels.get(row[0])
        if label is None:
            problems.append(f"architecture: unknown row label {row[0]!r}")
            continue
        mode = row[1]
        seen.add((label, mode))
        j = details.get((label, mode))
        if j is None:
            problems.append(f"architecture: no RESULT_JSON for {label} {mode}")
            continue
        late = j["lateness_ms"]
        want = [
            f"{j['display_fps']:.1f}",
            f"{j['cpu_process_pct']:.0f}",
            f"{j['cpu_ms_per_frame']:.1f}",
            f"{j['shown']} / {j['received']} / {j['dropped']}",
            (f"{late['p50']:.1f} / {late['p95']:.1f} / {late['max']:.1f}"
             if mode == "realtime" else "—"),
        ]
        got = row[2:]
        # run_all rounds `28` from 27.52 and `9.2` from 9.172 exactly the same way.
        for column, (a, b) in zip(header[2:], zip(got, want)):
            if a.replace("**", "") != b:
                problems.append(f"architecture: {label} {mode} {column}: {a!r} vs {b!r}")
    live = {(k[0], k[1]) for k in details if k[1] in ("realtime", "max", "upload")}
    if seen != live:
        problems.append(f"architecture: table rows {sorted(seen)} != log rows {sorted(live)}")


def spike_b_unlocked11(problems: list[str], show: bool) -> None:
    """The 2026-12-21 unlocked-session `live` rerun (issue 22 residual) in
    spikes/b-audio-sync/README.md against
    docs/evidence/p2/unlocked11/logs/spike-b-live-r{1..5}.log: four 60 s
    result rows (r2-r5) plus the watchdog-ended r1 (no result row). Each
    README cell is built from the log's RESULT_ROW / RESULT_JSON; the JSON
    numbers are cross-checked against the row within the run_all rounding
    half-step; the device must be the built-in speaker (not ToDesk)."""
    readme = ROOT / "spikes/b-audio-sync/README.md"
    base = ROOT / "docs/evidence/p2/unlocked11/logs"
    header = ["轮次", "标签", "刷新率 Hz", "interval p50 ms", "lead ms（来源）",
              "frames", "mean", "p50", "p95", "p99", "max", "drift", "latency", "callbacks"]
    want: list[list[str]] = []
    for n in (2, 3, 4, 5):
        log = base / f"spike-b-live-r{n}.log"
        rows = table_rows(log)
        objs = json_rows(log)
        if len(rows) != 1 or len(objs) != 1:
            problems.append(f"spike-b unlocked11: {log.name}: expected 1 row and 1 json, "
                            f"found {len(rows)} / {len(objs)}")
            continue
        row = rows[0]
        if len(row) != 16:
            problems.append(f"spike-b unlocked11: {log.name}: RESULT_ROW has {len(row)} cells, expected 16")
            continue
        j = next(iter(objs.values()))
        got = dict(zip(header, [
            f"r{n}", row[0], f"{j['refresh_hz']:.2f}", f"{j['interval_ms']['p50']:.2f}",
            f"{j['live_lead_ms']:.2f} ({j['live_lead_source']})", row[2], row[3], row[4],
            row[5], row[6], row[7], row[8], row[9], str(j["callbacks"]),
        ]))
        want.append(list(got.values()))
        # the row itself must agree with its JSON
        fields = ["label", "mode", "frames", "mean", "p50", "p95", "p99", "max", "drift",
                  "latency", "cb", "draw", "render", "interval", "offset", "lead"]
        r = dict(zip(fields, row))
        e = j["sync_error_ms"]
        numeric = {
            "mean": e["mean"], "p50": e["abs_p50"], "p95": e["abs_p95"],
            "p99": e["abs_p99"], "max": e["abs_max"], "drift": j["drift_ms"],
            "latency": j["latency_ms"], "interval": j["interval_ms"]["p50"],
            "lead": j["live_lead_ms"],
        }
        if r["frames"] != str(j["frames"]):
            problems.append(f"spike-b unlocked11 r{n}: frames {r['frames']} vs {j['frames']}")
        if r["cb"] != str(j["buffer_frames"]):
            problems.append(f"spike-b unlocked11 r{n}: cb {r['cb']} vs {j['buffer_frames']}")
        for key, value in numeric.items():
            if abs(float(r[key]) - value) > 0.006:
                problems.append(f"spike-b unlocked11 r{n}: {key} row {r[key]} vs json {value}")
        if j.get("measured_s") != 60.0:
            problems.append(f"spike-b unlocked11 r{n}: measured_s {j.get('measured_s')}")
        if j.get("device") != "MacBook Air扬声器":
            problems.append(f"spike-b unlocked11 r{n}: device {j.get('device')!r}")
        if j.get("latency_frames") != 364:
            problems.append(f"spike-b unlocked11 r{n}: latency_frames {j.get('latency_frames')}")
        if j.get("live_lead_source") != "measured":
            problems.append(f"spike-b unlocked11 r{n}: live_lead_source {j.get('live_lead_source')!r}")
    r1 = base / "spike-b-live-r1.log"
    if not r1.exists():
        problems.append(f"spike-b unlocked11: missing {r1}")
    else:
        text = r1.read_text()
        if "RESULT_ROW " in text:
            problems.append("spike-b unlocked11: r1 should have no RESULT_ROW (watchdog-ended)")
        if "no complete measurement" not in text or "WATCHDOG" not in text:
            problems.append("spike-b unlocked11: r1 is not the watchdog-ended log")
    if show:
        print("== spike B unlocked 2026-12-21 (RESULT_ROW/JSON order) ==")
        for row in want:
            print("| " + " | ".join(row) + " |")
    found = False
    for table in markdown_tables(readme):
        if table and table[0] == header:
            found = True
            if table[1:] == want:
                return
            for a, b in zip(table[1:], want):
                if a != b:
                    problems.append(f"spike-b unlocked11: readme {a}\n  log: {b}")
            if len(table) - 1 != len(want):
                problems.append(f"spike-b unlocked11: readme has {len(table)-1} rows, logs {len(want)}")
    if not found:
        problems.append(f"spike-b unlocked11: no table with header {header!r} in {readme}")


def spike_a_soft_live(problems: list[str], show: bool) -> None:
    """The 2026-12-21 software-decode on-screen realtime 60 s rows (70 s
    clips) appended to spikes/a-video-to-gpui/README.md, against
    docs/evidence/p2/unlocked11/logs/spike-a-soft-live-*.log. The runs took
    place with the display link delivering ~30 Hz paint callbacks and the
    window not the key window (window_active_ratio < 1), so both the callback
    rate (vsync_fps) and the active ratio are table columns."""
    readme = ROOT / "spikes/a-video-to-gpui/README.md"
    base = ROOT / "docs/evidence/p2/unlocked11/logs"
    header = ["片源", "后端", "模式", "刷新回调 fps", "interval p50 ms", "refresh_hz",
              "窗口活跃", "显示帧率", "进程 CPU%", "每帧 CPU ms",
              "shown / received / dropped", "窗口内丢帧率",
              "lateness p50 / p95 / max ms", "首帧 ms"]
    want: list[list[str]] = []
    for clip in ("h264-1080p30-70s", "h264-4kp30-70s", "hevc-4kp30-70s"):
        log = base / f"spike-a-soft-live-{clip}.log"
        if not log.exists():
            problems.append(f"spike-a soft live: missing {log}")
            continue
        objs = [o for o in json_rows(log).values() if o.get("mode") == "realtime"]
        if len(objs) != 1:
            problems.append(f"spike-a soft live: {log.name}: expected 1 realtime RESULT_JSON, found {len(objs)}")
            continue
        j = objs[0]
        if j.get("hwaccel") != "software" or j.get("hw_frames") != 0 or j.get("sw_frames", 0) <= 0:
            problems.append(f"spike-a soft live: {clip}: not a software-decoded run "
                            f"(hwaccel={j.get('hwaccel')!r}, hw_frames={j.get('hw_frames')}, "
                            f"sw_frames={j.get('sw_frames')})")
        if j.get("timed_out") or j.get("never_painted"):
            problems.append(f"spike-a soft live: {clip}: incomplete on-screen run "
                            f"(timed_out={j.get('timed_out')}, never_painted={j.get('never_painted')})")
        if j.get("measured_s") != 60.0:
            problems.append(f"spike-a soft live: {clip}: measured_s {j.get('measured_s')}")
        if j.get("duration_s") != 70.0:
            problems.append(f"spike-a soft live: {clip}: duration_s {j.get('duration_s')} (not the 70 s clip)")
        late = j["lateness_ms"]
        want.append([
            clip, "软件", "realtime", f"{j['vsync_fps']:.2f}", f"{j['interval_ms']['p50']:.2f}",
            f"{j['refresh_hz']:.1f}", f"{j['window_active_ratio']:.2f}",
            f"{j['display_fps']:.3f}", f"{j['cpu_process_pct']:.0f}",
            f"{j['cpu_ms_per_frame']:.1f}",
            f"{j['shown']} / {j['received']} / {j['dropped']}",
            f"{j['drop_rate_pct']:.3f}%",
            f"{late['p50']:.1f} / {late['p95']:.1f} / {late['max']:.1f}",
            f"{j['first_frame_ms']:.0f}",
        ])
    if show:
        print("== spike A software realtime 60 s (2026-12-21) ==")
        for row in want:
            print("| " + " | ".join(row) + " |")
    found = False
    for table in markdown_tables(readme):
        if table and table[0] == header:
            found = True
            if table[1:] == want:
                return
            for a, b in zip(table[1:], want):
                if a != b:
                    problems.append(f"spike-a soft live: readme {a}\n  log: {b}")
            if len(table) - 1 != len(want):
                problems.append(f"spike-a soft live: readme has {len(table)-1} rows, logs {len(want)}")
    if not found:
        problems.append(f"spike-a soft live: no table with header {header!r} in {readme}")


def architecture_unlocked11(problems: list[str], show: bool) -> None:
    """The two new subset tables in docs/ARCHITECTURE.md §5 (2026-12-21
    unlocked rerun: Spike B live 60/30 Hz and Spike A software realtime)
    checked cell by cell against the same logs the full README tables use."""
    doc = ROOT / "docs/ARCHITECTURE.md"
    base = ROOT / "docs/evidence/p2/unlocked11/logs"
    tables = markdown_tables(doc)

    def check(name: str, header: list[str], want: list[list[str]]) -> None:
        found = False
        for table in tables:
            if table and table[0] == header:
                found = True
                if table[1:] == want:
                    return
                for a, b in zip(table[1:], want):
                    if a != b:
                        problems.append(f"architecture {name}: table {a}\n  log: {b}")
                if len(table) - 1 != len(want):
                    problems.append(f"architecture {name}: table has {len(table)-1} rows, logs {len(want)}")
        if not found:
            problems.append(f"architecture {name}: no table with header {header!r}")

    # Spike B live subset: r5, r3, r2, r4
    b_header = ["轮次", "刷新状态", "帧数", "lead ms（来源）", "mean", "p95", "max", "drift"]
    state = {"r5": "60 Hz", "r3": "30 Hz", "r2": "60 Hz，漏刷新", "r4": "60 Hz，漏刷新"}
    b_want: list[list[str]] = []
    for r in ("r5", "r3", "r2", "r4"):
        log = base / f"spike-b-live-{r}.log"
        objs = json_rows(log)
        rows = table_rows(log)
        if len(objs) != 1 or len(rows) != 1:
            problems.append(f"architecture spike-b unlocked11: {log.name}: expected 1 RESULT_JSON and 1 RESULT_ROW")
            continue
        j = next(iter(objs.values()))
        row = rows[0]  # label|mode|frames|mean|p50|p95|p99|max|drift|latency|... (RESULT_ROW)
        drift = row[8]
        if not drift.startswith(("-", "+")):
            drift = "+" + drift
        b_want.append([
            r, state[r], row[2],
            f"{j['live_lead_ms']:.2f} ({j['live_lead_source']})",
            row[3], row[5], row[7], drift,
        ])
    if show:
        print("== ARCHITECTURE spike B subset ==")
        for row in b_want:
            print("| " + " | ".join(row) + " |")
    check("spike-b unlocked11", b_header, b_want)

    # Spike A software realtime subset
    a_header = ["片源", "刷新回调 fps", "interval p50 ms", "窗口活跃", "显示帧率", "进程 CPU%",
                "每帧 CPU ms", "shown / received / dropped", "lateness p50 / p95 / max ms"]
    a_want: list[list[str]] = []
    for clip in ("h264-1080p30-70s", "h264-4kp30-70s", "hevc-4kp30-70s"):
        log = base / f"spike-a-soft-live-{clip}.log"
        objs = [o for o in json_rows(log).values() if o.get("mode") == "realtime"]
        if len(objs) != 1:
            problems.append(f"architecture spike-a soft live: {log.name}: expected 1 realtime RESULT_JSON")
            continue
        j = objs[0]
        late = j["lateness_ms"]
        a_want.append([
            clip, f"{j['vsync_fps']:.2f}", f"{j['interval_ms']['p50']:.2f}",
            f"{j['window_active_ratio']:.2f}", f"{j['display_fps']:.2f}",
            f"{j['cpu_process_pct']:.0f}", f"{j['cpu_ms_per_frame']:.1f}",
            f"{j['shown']} / {j['received']} / {j['dropped']}",
            f"{late['p50']:.1f} / {late['p95']:.1f} / {late['max']:.1f}",
        ])
    if show:
        print("== ARCHITECTURE spike A software subset ==")
        for row in a_want:
            print("| " + " | ".join(row) + " |")
    check("spike-a soft live", a_header, a_want)


def main() -> int:
    show = "--print" in sys.argv
    problems: list[str] = []
    spike_a(problems, show)
    spike_b(problems, show)
    spike_b_builtin(problems, show)
    spike_b_unlocked11(problems, show)
    spike_a_soft_live(problems, show)
    architecture(problems)
    architecture_unlocked11(problems, show)
    if show:
        return 0
    if problems:
        print("\n".join(problems))
        print("spike tables: MISMATCH")
        return 1
    print("spike tables: all rows match the logs")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
