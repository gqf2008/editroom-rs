#!/usr/bin/env python3
"""Issue 5 tables: generated from the raw logs and checked against the READMEs.

Sources (copies of the spikes' own results logs):
  logs/spike-a-hw-unlocked.log     unlocked round: decode / offscreen /
                                   60 Hz 10 s / 60 s long / on-screen realtime
  logs/spike-a-hw-seek-multi.log   fixed binary (locked session): seek + multi
  logs/spike-c-timeline.log        spikes/c-timeline/run_all.sh output

  python3 docs/evidence/p2/spike5/spike5-tables.py --print   # markdown tables
  python3 docs/evidence/p2/spike5/spike5-tables.py --check   # verify the READMEs

Every table is built from the RESULT_ROW / RESULT_JSON lines of the logs —
nothing in the READMEs is typed by hand. `--check` finds, for each table, a
markdown table with the same header in the target README whose data rows are
exactly the generated rows.
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[4]
HERE = Path(__file__).resolve().parent
# Two hardware-matrix logs (see docs/evidence/p2/spike5/REPORT.md §2/§8):
#  - unlocked round (16:34-16:52, pre-fix binary): decode, offscreen unpaced,
#    10 s 60 Hz paced, 60 s offscreen paced, on-screen realtime — modes whose
#    single pipeline decoder P1-1 did not change;
#  - locked round (fixed binary, SPIKE_SKIP_SHORT=1 SPIKE_SKIP_LONG=1): the
#    corrected seek and multi runs (28 runs; background_decoders must be 0).
HW_UNLOCKED_LOG = HERE / "logs/spike-a-hw-unlocked.log"
HW_SEEK_MULTI_LOG = HERE / "logs/spike-a-hw-seek-multi.log"
C_LOG = HERE / "logs/spike-c-timeline.log"
README_A = ROOT / "spikes/a-video-to-gpui/README.md"
README_C = ROOT / "spikes/c-timeline/README.md"

ROW_COLUMNS = [
    "label", "mode", "pace", "fps", "cpu%", "dec-thr%", "cpu/f ms", "sws", "pack",
    "paint", "frame", "render", "hwaccel", "hw_engaged", "readback", "rss",
]

BACKEND = {"software": "软件", "videotoolbox": "VideoToolbox"}


def parse_log(path: Path) -> tuple[list[dict], list[dict]]:
    rows, objects = [], []
    for line in path.read_text().splitlines():
        if line.startswith("RESULT_ROW "):
            cells = line[len("RESULT_ROW "):].split("|")
            if len(cells) == len(ROW_COLUMNS):
                rows.append(dict(zip(ROW_COLUMNS, cells)))
        elif line.startswith("RESULT_JSON "):
            objects.append(json.loads(line[len("RESULT_JSON "):]))
    return rows, objects


HW_MODES = {"decode", "offscreen", "seek", "multi", "realtime"}
TIMELINE_MODES = {"offscreen", "live"}


def _cells_problems(path: Path, allowed_modes: set[str], expected_rows: int,
                    problems: list[str]) -> list[tuple[str, list[str]]]:
    rows = []
    for number, line in enumerate(path.read_text().splitlines(), 1):
        if not line.startswith("RESULT_ROW "):
            continue
        cells = line[len("RESULT_ROW "):].split("|")
        if len(cells) != len(ROW_COLUMNS):
            problems.append(f"{path.name} line {number}: RESULT_ROW has {len(cells)} cells, "
                            f"expected {len(ROW_COLUMNS)}: {line[:120]}")
            continue
        if cells[1] not in allowed_modes:
            problems.append(f"{path.name} line {number}: bad mode column {cells[1]!r} "
                            f"(a shifted failure row?): {line[:120]}")
            continue
        if any("exit" in cell for cell in cells):
            problems.append(f"{path.name} line {number}: a failed run row is present: "
                            f"{line[:120]}")
            continue
        rows.append((cells[0], cells))
    if len(rows) != expected_rows:
        problems.append(f"{path.name}: expected {expected_rows} RESULT_ROW lines, found {len(rows)}")
    return rows


def validate_unlocked_log(path: Path, problems: list[str]) -> list[dict]:
    """decode / offscreen / realtime only, 47 runs, 16 columns, no exit rows."""
    _cells_problems(path, {"decode", "offscreen", "realtime"}, 47, problems)
    objects = parse_log(path)[1]
    if len(objects) != 47:
        problems.append(f"{path.name}: expected 47 RESULT_JSON lines, found {len(objects)}")
    labels = [o["label"] for o in objects]
    if sum(1 for o in objects if o.get("mode") == "realtime") != 3:
        problems.append(f"{path.name}: expected 3 realtime runs")
    for obj in objects:
        if obj.get("mode") in ("seek", "multi"):
            problems.append(f"{path.name}: unexpected {obj['mode']} run {labels}")
    return objects


def validate_seek_multi_log(path: Path, problems: list[str]) -> list[dict]:
    """Corrected seek (10) + multi (18) runs: no background decoder, no exit
    rows, all hardware rows engaged."""
    _cells_problems(path, {"seek", "multi"}, 28, problems)
    objects = parse_log(path)[1]
    if len(objects) != 28:
        problems.append(f"{path.name}: expected 28 RESULT_JSON lines, found {len(objects)}")
    modes = {}
    for obj in objects:
        mode = obj.get("mode")
        modes[mode] = modes.get(mode, 0) + 1
        block = obj.get(mode, {})
        if block.get("background_decoders") != 0:
            problems.append(
                f"{path.name} {obj['label']} {mode} {obj['hwaccel']}: "
                f"background_decoders={block.get('background_decoders')!r} (must be 0)"
            )
        if obj.get("hwaccel") == "videotoolbox":
            if obj.get("hw_engaged") is not True or obj.get("hw_frames", 0) == 0:
                problems.append(f"{path.name} {obj['label']} {mode}: hardware not engaged")
            if obj.get("sw_frames") != 0:
                problems.append(f"{path.name} {obj['label']} {mode}: software frames present")
    if modes.get("seek") != 10 or modes.get("multi") != 18:
        problems.append(f"{path.name}: expected 10 seek + 18 multi, found {modes}")
    return objects


def validate_timeline_log(path: Path, problems: list[str]) -> None:
    rows = 0
    for number, line in enumerate(path.read_text().splitlines(), 1):
        if not line.startswith("RESULT_ROW "):
            continue
        rows += 1
        cells = line[len("RESULT_ROW "):].split("|")
        if len(cells) != 14:
            problems.append(f"timeline log line {number}: RESULT_ROW has {len(cells)} cells, "
                            f"expected 14: {line[:120]}")
            continue
        if cells[1] not in TIMELINE_MODES:
            problems.append(f"timeline log line {number}: bad mode column {cells[1]!r}: "
                            f"{line[:120]}")
        if any("exit" in cell for cell in cells):
            problems.append(f"timeline log line {number}: a failed run row is present: "
                            f"{line[:120]}")
    if rows == 0:
        problems.append("timeline log has no RESULT_ROW lines")


def find_object(objects: list[dict], label: str, mode: str, hw: str, pace: float,
                streams: int = 0) -> dict:
    for obj in objects:
        if obj.get("label") != label or obj.get("mode") != mode:
            continue
        if obj.get("hwaccel") != hw:
            continue
        if abs(obj.get("pace_hz", 0.0) - pace) > 1e-6:
            continue
        if streams and obj.get("multi", {}).get("streams") != streams:
            continue
        if obj.get("multi") and not streams:
            continue
        return obj
    raise KeyError(f"no RESULT_JSON for {label} {mode} {hw} pace={pace} streams={streams}")


def fmt_summary(obj: dict, key: str, digits: int = 1) -> str:
    stats = obj[key]
    return f"{stats['p50']:.{digits}f} / {stats['p95']:.{digits}f} / {stats['max']:.{digits}f}"


def table(header: list[str], rows: list[list[str]]) -> list[str]:
    lines = ["| " + " | ".join(header) + " |",
             "| " + " | ".join("---" for _ in header) + " |"]
    for row in rows:
        assert len(row) == len(header), (header, row)
        lines.append("| " + " | ".join(row) + " |")
    return lines


def hw_decode_table(rows: list[dict]) -> list[str]:
    """Decode-only and unpaced offscreen, software vs VideoToolbox."""
    header = ["片源", "后端", "模式", "fps", "进程 CPU%", "解码线程%", "每帧 CPU ms", "sws p50",
              "readback p50", "pack p50", "paint p50", "frame p50", "render p50", "峰值 RSS MiB"]
    clips = ["h264-1080p30", "hevc-1080p30", "h264-4kp30", "hevc-4kp30", "h264-4kp60", "hevc-4kp60"]
    out = []
    for clip in clips:
        for hw in ("software", "videotoolbox"):
            for mode in ("decode", "offscreen"):
                match = [r for r in rows if r["label"] == clip and r["mode"] == mode
                         and r["hwaccel"] == hw and r["pace"] == "-"]
                if not match:
                    raise KeyError(f"missing row {clip} {hw} {mode}")
                r = match[0]
                out.append([r["label"], BACKEND[r["hwaccel"]], r["mode"], r["fps"], r["cpu%"],
                            r["dec-thr%"], r["cpu/f ms"], r["sws"], r["readback"], r["pack"],
                            r["paint"], r["frame"], r["render"], r["rss"]])
    return table(header, out)


def hw_paced_table(objects: list[dict]) -> list[str]:
    """60 Hz emulated playback of the 10 s clips."""
    header = ["片源", "后端", "fps", "进程 CPU%", "每帧 CPU ms", "shown / received / dropped",
              "窗口内丢帧率", "重叠 p50 / p95 / max ms", "ticks / repeats / skipped / overruns / late",
              "峰值 RSS MiB"]
    clips = ["h264-1080p30", "hevc-1080p30", "h264-4kp30", "hevc-4kp30", "h264-4kp60", "hevc-4kp60"]
    out = []
    for clip in clips:
        for hw in ("software", "videotoolbox"):
            j = find_object(objects, clip, "offscreen", hw, 60.0)
            lateness = j["lateness_ms"]
            late = " / ".join(f"{lateness[k]:.1f}" for k in ("p50", "p95", "max"))
            grid = " / ".join(str(j[k]) for k in
                              ("ticks", "repeats", "skipped", "overruns", "late_ticks"))
            out.append([clip, BACKEND[hw], f"{j['display_fps']:.1f}",
                        f"{j['cpu_process_pct']:.1f}", f"{j['cpu_ms_per_frame']:.1f}",
                        f"{j['shown']} / {j['received']} / {j['dropped']}",
                        f"{j['drop_rate_pct']:.2f}%", late, grid, f"{j['peak_rss_mib']:.0f}"])
    return table(header, out)


def hw_seek_table(objects: list[dict]) -> list[str]:
    header = ["片源", "后端", "目标数", "到达 p50 / p95 / max ms", "仅 seek 调用 p50 ms",
              "每次解码帧数", "失败", "未覆盖", "硬件 / 软件帧"]
    clips = ["h264-1080p30", "hevc-1080p30", "h264-4kp30", "hevc-4kp30", "hevc-1080p30-opengop"]
    out = []
    for clip in clips:
        for hw in ("software", "videotoolbox"):
            obj = find_object(objects, clip, "seek", hw, 0.0)
            j = obj["seek"]
            out.append([clip, BACKEND[hw], str(j["targets"]), fmt_summary(j, "reach_ms"),
                        f"{j['seek_call_ms']['p50']:.2f}", f"{j['frames_per_seek_mean']:.1f}",
                        str(j["failures"]), str(j["uncovered"]),
                        f"{obj['hw_frames']} / {obj['sw_frames']}"])
    return table(header, out)


def hw_multi_table(objects: list[dict]) -> list[str]:
    header = ["片源", "后端", "路数", "成功路数", "合计 fps", "每路 fps", "进程 CPU%",
              "解码线程 CPU% 和", "每帧解码 ms", "硬件 / 软件帧", "峰值 RSS MiB"]
    clips = ["h264-1080p30", "h264-4kp30", "hevc-4kp30"]
    out = []
    for clip in clips:
        for hw in ("software", "videotoolbox"):
            for streams in (1, 2, 4):
                obj = find_object(objects, clip, "multi", hw, 0.0, streams)
                m = obj["multi"]
                per = " / ".join(f"{n / m['window_s']:.1f}" for n in m["per_stream_frames"])
                out.append([clip, BACKEND[hw], str(m["streams"]), str(m["streams_ok"]),
                            f"{m['fps']:.1f}", per, f"{m['process_cpu_pct']:.1f}",
                            f"{m['thread_cpu_pct_sum']:.1f}", f"{m['decode_ms_per_frame']:.1f}",
                            f"{obj['hw_frames']} / {obj['sw_frames']}",
                            f"{obj['peak_rss_mib']:.0f}"])
    return table(header, out)


def long_playback_table(objects: list[dict], live_objects: list[dict]) -> list[str]:
    header = ["片源", "后端", "模式", "节奏", "显示帧率", "进程 CPU%", "每帧 CPU ms",
              "shown / received / dropped", "窗口内丢帧率", "重叠 p50 / p95 / max ms", "首帧 ms"]
    labels = ["h264-1080p30-70s", "hevc-1080p30-70s", "h264-4kp30-70s", "hevc-4kp30-70s"]
    out = []
    for label in labels:
        for hw in ("software", "videotoolbox"):
            j = find_object(objects, label, "offscreen", hw, 60.0)
            lateness = j["lateness_ms"]
            late = " / ".join(f"{lateness[k]:.1f}" for k in ("p50", "p95", "max"))
            out.append([label, BACKEND[hw], "offscreen", "60Hz", f"{j['display_fps']:.1f}",
                        f"{j['cpu_process_pct']:.1f}", f"{j['cpu_ms_per_frame']:.1f}",
                        f"{j['shown']} / {j['received']} / {j['dropped']}",
                        f"{j['drop_rate_pct']:.2f}%", late, f"{j['first_frame_ms']:.0f}"])
    if len(live_objects) != 3:
        raise KeyError(f"expected 3 realtime 60 s runs, found {len(live_objects)}")
    for j in sorted(live_objects, key=lambda o: labels.index(o["label"])):
        lateness = j["lateness_ms"]
        late = " / ".join(f"{lateness[k]:.1f}" for k in ("p50", "p95", "max"))
        out.append([j["label"], BACKEND[j["hwaccel"]], "realtime", "-",
                    f"{j['display_fps']:.1f}", f"{j['cpu_process_pct']:.1f}",
                    f"{j['cpu_ms_per_frame']:.1f}",
                    f"{j['shown']} / {j['received']} / {j['dropped']}",
                    f"{j['drop_rate_pct']:.2f}%", late, f"{j['first_frame_ms']:.0f}"])
    return table(header, out)


def timeline_rows(path: Path) -> list[list[str]]:
    """Timeline result rows keep their own 14-column format (see run_all.sh)."""
    out = []
    for line in path.read_text().splitlines():
        if line.startswith("RESULT_ROW "):
            cells = line[len("RESULT_ROW "):].split("|")
            if len(cells) == 14:
                out.append(cells)
    return out


def timeline_table_from_rows(raw: list[list[str]]) -> list[str]:
    header = ["运行", "模式", "片段数", "视图", "节奏", "fps", "frame p50", "frame p95",
              "frame p99", "frame max", "render p95", "进程 CPU%", "每帧 CPU ms", "峰值 RSS MiB"]
    return table(header, raw)


def timeline_detail_table(objects: list[dict]) -> list[str]:
    header = ["运行", "绘制（片段 / quad / 文字）", "帧数", "间隔 p50 / p95 ms", "frame p95 ms",
              "预算（p95 ≤ 20 ms）", "canvas px", "窗口活跃"]
    out = []
    for obj in objects:
        if obj.get("mode") not in ("offscreen", "live"):
            continue
        interval = obj["interval_ms"]
        out.append([
            obj["label"],
            f"{obj['last_frame_clips']} / {obj['last_frame_quads']} / {obj['last_frame_labels']}",
            str(obj["frames"]),
            f"{interval['p50']:.2f} / {interval['p95']:.2f}",
            f"{obj['frame_ms']['p95']:.2f}",
            "PASS" if obj["budget_ok"] else "FAIL",
            f"{obj['canvas_px'][0]}×{obj['canvas_px'][1]}",
            f"{obj['window_active_ratio'] * 100:.0f}%" if obj.get("window_active_ratio") is not None else "n/a",
        ])
    return table(header, out)


def markdown_tables(text: str) -> list[list[list[str]]]:
    tables, current = [], []
    for line in text.splitlines():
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


def check(readme: Path, name: str, table_lines: list[str], problems: list[str]) -> None:
    header = [c.strip() for c in table_lines[0].strip("|").split("|")]
    want = [[c.strip() for c in line.strip("|").split("|")] for line in table_lines[2:]]
    for candidate in markdown_tables(readme.read_text()):
        if candidate[0] == header and candidate[1:] == want:
            return
    # Find the closest table with this header to report the drift.
    best = None
    for candidate in markdown_tables(readme.read_text()):
        if candidate[0] == header:
            overlap = sum(1 for a, b in zip(candidate[1:], want) if a == b)
            if best is None or overlap > best[0]:
                best = (overlap, candidate)
    problems.append(f"{name}: no table in {readme} matches the log")
    if best:
        got = best[1][1:]
        for index, (a, b) in enumerate(zip(got, want)):
            if a != b:
                problems.append(f"  row {index}: readme {a}\n            log    {b}")
        if len(got) != len(want):
            problems.append(f"  readme has {len(got)} rows, the log {len(want)}")


def build(problems: list[str] | None = None) -> dict[str, tuple[Path, str, list[str]]]:
    check_problems: list[str] = [] if problems is None else problems
    unlocked_objects = validate_unlocked_log(HW_UNLOCKED_LOG, check_problems)
    seek_multi_objects = validate_seek_multi_log(HW_SEEK_MULTI_LOG, check_problems)
    validate_timeline_log(C_LOG, check_problems)
    hw_rows, unlocked_rows_objects = parse_log(HW_UNLOCKED_LOG)
    seek_rows, _ = parse_log(HW_SEEK_MULTI_LOG)
    hw_rows = hw_rows + seek_rows
    hw_objects = unlocked_objects + seek_multi_objects
    live_objects = [o for o in unlocked_objects if o.get("mode") == "realtime"]
    c_raw = timeline_rows(C_LOG)
    _, c_objects = parse_log(C_LOG)
    return {
        "hw-decode": (README_A, "硬解 decode / offscreen", hw_decode_table(hw_rows)),
        "hw-paced": (README_A, "硬解 60 Hz 模拟播放", hw_paced_table(hw_objects)),
        "hw-seek": (README_A, "硬解 seek", hw_seek_table(hw_objects)),
        "hw-multi": (README_A, "硬解多路", hw_multi_table(hw_objects)),
        "long-playback": (README_A, "60 s 不循环播放",
                          long_playback_table(hw_objects, live_objects)),
        "timeline": (README_C, "时间线画布", timeline_table_from_rows(c_raw)),
        "timeline-detail": (README_C, "时间线画布明细", timeline_detail_table(c_objects)),
    }


def main() -> int:
    problems: list[str] = []
    tables = build(problems)
    if "--print" in sys.argv:
        for name, (_, title, lines) in tables.items():
            print(f"== {name}: {title} ==")
            print("\n".join(lines))
            print()
        return 0
    for name, (readme, title, lines) in tables.items():
        check(readme, f"{name} ({title})", lines, problems)
    if problems:
        print("\n".join(problems))
        print("spike5 tables: MISMATCH")
        return 1
    print(f"spike5 tables: all {len(tables)} tables match the logs")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
