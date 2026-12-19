#!/usr/bin/env python3
"""Long-project export memory benchmark for editroom-mcp (Wave 3 C scaling cases + Wave 4 X 1 h cases).

Runs a real `editroom-mcp --http <project.room> --port 0` server and calls
`export` (the composed export / WAV audio export) over MCP Streamable HTTP
while sampling the server process's RSS (ps -o rss=) every 20 ms. Records
baseline/peak RSS, elapsed time, output size and ffprobe facts as
`RESULT_JSON` lines.

Cases:
  video-1h-3tracks : 1 h timeline (3600 s), 3 solid video tracks, 64x36, fps 1
                     (3600 frames) -> composed mp4 (no audio). Measures the
                     video path's memory over a whole hour of timeline.
  audio-60s-1track / audio-300s-1track / audio-300s-2tracks :
                     WAV audio exports of a generated 8 kHz tone placed on 1
                     or 2 audio tracks (Wave 3 C's scaling cases; kept for
                     comparison with `wave3-mcp-export/`).
  audio-1h-2tracks : 1 h x 2 audio tracks, WAV export with a -14 LUFS
                     target (Wave 4 X, issue 9: the streaming mix).
  video-audio-1h-multitrack : 1 h timeline with 2 solid video tracks
                     (64x36 @ 1 fps) and 2 audio tracks (the second ducks
                     under the first) -> composed mp4 with h264 video and
                     aac audio: the whole composed export at 1 h.
  audio-1h-1track  : 1 h x 1 audio track (the track-count dimension).

Every case records the server process's baseline/peak RSS, elapsed time,
output size, ffprobe streams and (for outputs with sound) ffmpeg ebur128
integrated loudness / true peak.

    python3 scripts/mcp-long-export.py --bin <editroom-mcp> --work <dir> \
        --log docs/evidence/p2/wave3-mcp-export/raw.log
"""

from __future__ import annotations

import argparse
import array
import http.client
import json
import math
import os
import platform
import re
import shutil
import subprocess
import sys
import threading
import time
import uuid
import wave


def uid() -> str:
    return str(uuid.uuid4()).upper()


class Client:
    def __init__(self, port: int):
        self.port = port
        self.session: str | None = None
        self.next_id = 0

    def post(self, method: str, params: dict | None = None, *, notification: bool = False) -> dict | None:
        message: dict = {"jsonrpc": "2.0", "method": method}
        if not notification:
            self.next_id += 1
            message["id"] = self.next_id
        if params is not None:
            message["params"] = params
        body = json.dumps(message).encode()
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=900)
        connection.putrequest("POST", "/mcp", skip_host=True, skip_accept_encoding=True)
        connection.putheader("Host", f"127.0.0.1:{self.port}")
        connection.putheader("Content-Type", "application/json")
        connection.putheader("Accept", "application/json, text/event-stream")
        if self.session:
            connection.putheader("Mcp-Session-Id", self.session)
        connection.putheader("Content-Length", str(len(body)))
        connection.endheaders()
        connection.send(body)
        response = connection.getresponse()
        data = response.read()
        headers = {name.lower(): value for name, value in response.getheaders()}
        if "mcp-session-id" in headers:
            self.session = headers["mcp-session-id"]
        status = response.status
        connection.close()
        if notification:
            return None
        parsed = json.loads(data) if data else None
        if status != 200 or parsed is None:
            raise RuntimeError(f"MCP HTTP {status}: {data[:200]!r}")
        if "error" in parsed:
            raise RuntimeError(f"MCP error: {parsed['error']}")
        return parsed

    def initialize(self) -> None:
        self.post("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                 "clientInfo": {"name": "mcp-long-export", "version": "1"}})
        self.post("notifications/initialized", notification=True)

    def call(self, name: str, arguments: dict) -> tuple[bool, str, dict | None]:
        parsed = self.post("tools/call", {"name": name, "arguments": arguments})
        result = parsed["result"]
        content = result.get("content", [])
        text = content[0].get("text", "") if content else ""
        if result.get("isError"):
            return True, text, None
        try:
            payload = json.loads(text)
        except json.JSONDecodeError:
            payload = None
        return False, text, payload


def rss_kb(pid: int) -> int:
    try:
        output = subprocess.check_output(["ps", "-o", "rss=", "-p", str(pid)], text=True).strip()
        return int(output) if output else 0
    except (subprocess.SubprocessError, ValueError):
        return 0


def write_tone(path: str, seconds: float, rate: int = 8000) -> None:
    samples = array.array("h", (int(8000 * math.sin(2 * math.pi * 440 * i / rate))
                                for i in range(int(seconds * rate))))
    if sys.byteorder != "little":
        samples.byteswap()
    with wave.open(path, "wb") as output:
        output.setnchannels(1)
        output.setsampwidth(2)
        output.setframerate(rate)
        output.writeframes(samples.tobytes())


def write_tone_ffmpeg(ffmpeg: str, path: str, seconds: float, rate: int = 8000) -> None:
    """A 1 h tone fixture: 8 kHz mono PCM16 WAV (16 KiB/s), made by ffmpeg."""
    subprocess.run(
        [ffmpeg, "-y", "-hide_banner", "-loglevel", "error", "-f", "lavfi",
         "-i", f"sine=frequency=440:sample_rate={rate}",
         "-ac", "1", "-c:a", "pcm_s16le", "-t", f"{seconds}",
         path],
        check=True,
    )


def ebur128(ffmpeg: str, path: str) -> tuple[float | None, float | None]:
    """ffmpeg's ebur128=peak=true summary: (integrated LUFS, true peak dBFS)."""
    output = subprocess.run(
        [ffmpeg, "-hide_banner", "-nostats", "-i", path,
         "-filter_complex", "ebur128=peak=true", "-f", "null", "-"],
        capture_output=True, text=True,
    )
    integrated = None
    true_peak = None
    for line in output.stderr.splitlines():
        trimmed = line.strip()
        if trimmed.startswith("I:") and integrated is None:
            parts = trimmed[2:].split()
            if parts:
                try:
                    integrated = float(parts[0])
                except ValueError:
                    pass
        if trimmed.startswith("Peak:") and true_peak is None:
            parts = trimmed[5:].split()
            if parts:
                try:
                    true_peak = float(parts[0])
                except ValueError:
                    pass
    return integrated, true_peak


def track(kind: str, **extra: object) -> dict:
    value = {"id": uid(), "kind": kind}
    value.update(extra)
    return value


def clip(track_id: str, kind: str, start: float, duration: float, **extra: object) -> dict:
    value = {"id": uid(), "trackID": track_id, "kind": kind, "start": start, "duration": duration}
    value.update(extra)
    return value


def room(project: dict) -> str:
    return json.dumps({"version": 1, "project": project}, indent=2)


def video_room() -> str:
    tracks = [track("video") for _ in range(3)]
    colors = [(0.9, 0.1, 0.1, 1.0), (0.1, 0.9, 0.1, 1.0), (0.1, 0.1, 0.9, 1.0)]
    clips = []
    for item, (r, g, b, a) in zip(tracks, colors):
        clips.append(clip(item["id"], "solid", 0.0, 3600.0,
                          color={"r": r, "g": g, "b": b, "a": a}))
    return room({
        "width": 64,
        "height": 36,
        "fps": 1.0,
        "videoTracks": tracks,
        "audioTracks": [track("audio")],
        "clips": clips,
        "assets": [],
    })


def video_audio_room(wav_path: str, seconds: float, video_tracks: int, audio_tracks: int) -> str:
    """A 1 h room with solid video tracks (64x36 @ 1 fps) and a tone on
    `audio_tracks` audio tracks; the second audio track ducks under the
    first."""
    asset_id = uid()
    vtracks = [track("video") for _ in range(video_tracks)]
    atracks = []
    for index in range(audio_tracks):
        if index == 1 and atracks:
            atracks.append(track("audio", duckUnder=atracks[0]["id"], duckDB=-12.0))
        else:
            atracks.append(track("audio"))
    colors = [(0.9, 0.1, 0.1, 1.0), (0.1, 0.9, 0.1, 1.0), (0.1, 0.1, 0.9, 1.0)]
    clips = []
    for item, (r, g, b, a) in zip(vtracks, colors):
        clips.append(clip(item["id"], "solid", 0.0, seconds,
                          color={"r": r, "g": g, "b": b, "a": a}))
    for item in atracks:
        clips.append(clip(item["id"], "audio", 0.0, seconds, assetID=asset_id,
                          sourceStart=0.0, gainDB=0.0))
    return room({
        "width": 64,
        "height": 36,
        "fps": 1.0,
        "videoTracks": vtracks,
        "audioTracks": atracks,
        "clips": clips,
        "assets": [{
            "id": asset_id,
            "path": wav_path,
            "name": os.path.splitext(os.path.basename(wav_path))[0],
            "kind": "audio",
            "duration": seconds,
            "width": 0,
            "height": 0,
            "fps": 0.0,
            "hasAudio": True,
        }],
    })


def audio_room(wav_path: str, seconds: float, tracks_count: int) -> str:
    asset_id = uid()
    audio_tracks = [track("audio") for _ in range(tracks_count)]
    clips = [
        clip(item["id"], "audio", 0.0, seconds, assetID=asset_id, sourceStart=0.0, gainDB=0.0)
        for item in audio_tracks
    ]
    return room({
        "width": 64,
        "height": 36,
        "fps": 30.0,
        "videoTracks": [track("video")],
        "audioTracks": audio_tracks,
        "clips": clips,
        "assets": [{
            "id": asset_id,
            "path": wav_path,
            "name": os.path.splitext(os.path.basename(wav_path))[0],
            "kind": "audio",
            "duration": seconds,
            "width": 0,
            "height": 0,
            "fps": 0.0,
            "hasAudio": True,
        }],
    })


def wait_for_server(process: subprocess.Popen, stderr_path: str) -> int:
    pattern = re.compile(r"listening on http://127\.0\.0\.1:(\d+)/mcp")
    deadline = time.time() + 30
    while time.time() < deadline:
        if process.poll() is not None:
            with open(stderr_path, "r", encoding="utf-8", errors="replace") as handle:
                raise RuntimeError(f"server exited early ({process.returncode}): {handle.read()[:400]}")
        try:
            with open(stderr_path, "r", encoding="utf-8", errors="replace") as handle:
                text = handle.read()
        except FileNotFoundError:
            text = ""
        match = pattern.search(text)
        if match:
            return int(match.group(1))
        time.sleep(0.05)
    raise RuntimeError("timed out waiting for the server endpoint")


def run_case(bin_path: str, work: str, name: str, room_text: str, export_args: dict,
             ffmpeg: str) -> dict:
    room_path = os.path.join(work, f"{name}.room")
    with open(room_path, "w", encoding="utf-8") as handle:
        handle.write(room_text)
    stdout_path = os.path.join(work, f"{name}.stdout")
    stderr_path = os.path.join(work, f"{name}.stderr")
    with open(stdout_path, "wb") as out, open(stderr_path, "wb") as err:
        process = subprocess.Popen(
            [bin_path, "--http", room_path, "--port", "0"],
            stdout=out, stderr=err, stdin=subprocess.DEVNULL,
        )
        try:
            port = wait_for_server(process, stderr_path)
            client = Client(port)
            client.initialize()
            baseline = rss_kb(process.pid)
            peak = baseline
            stop = threading.Event()

            def sample() -> None:
                nonlocal peak
                while not stop.is_set():
                    value = rss_kb(process.pid)
                    if value > peak:
                        peak = value
                    time.sleep(0.02)

            sampler = threading.Thread(target=sample, daemon=True)
            sampler.start()
            started = time.time()
            failed, text, payload = client.call("export", export_args)
            elapsed = time.time() - started
            stop.set()
            sampler.join(timeout=2)
            peak = max(peak, rss_kb(process.pid))
            if failed or payload is None:
                raise RuntimeError(f"export failed: {text[:400]}")
            output = export_args.get("path", "")
            size = os.path.getsize(output) if output and os.path.isfile(output) else 0
            probe = payload.get("ffprobe") or {}
            result = {
                "case": name,
                "status": payload.get("status"),
                "elapsed_s": round(elapsed, 3),
                "export_elapsed_s": payload.get("elapsed_seconds"),
                "baseline_rss_mib": round(baseline / 1024, 1),
                "peak_rss_mib": round(peak / 1024, 1),
                "delta_rss_mib": round((peak - baseline) / 1024, 1),
                "output_mib": round(size / 1024 / 1024, 2),
                "ffprobe_duration": probe.get("duration"),
                "ffprobe_streams": [
                    f"{s.get('kind')}:{s.get('codec')}:{s.get('channels') or s.get('width')}"
                    for s in probe.get("streams", [])
                ],
                "format": payload.get("format", "video"),
                "path": os.path.basename(output),
            }
            if payload.get("loudness_lufs") is not None:
                result["loudness_lufs"] = payload.get("loudness_lufs")
            if payload.get("true_peak_dbtp") is not None:
                result["true_peak_dbtp"] = payload.get("true_peak_dbtp")
            # ffmpeg's own measurement of the written file (independent of
            # the exporter's report).
            if output and os.path.isfile(output) and ffmpeg and any(
                    s.get("kind") == "audio" for s in probe.get("streams", [])):
                lufs, peak_db = ebur128(ffmpeg, output)
                result["ebur128_lufs"] = lufs
                result["ebur128_true_peak_dbfs"] = peak_db
            return result
        finally:
            process.terminate()
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)


def main() -> int:
    parser = argparse.ArgumentParser(description="editroom-mcp long-project export memory benchmark")
    parser.add_argument("--bin", required=True)
    parser.add_argument("--work", required=True)
    parser.add_argument("--log", required=True)
    parser.add_argument("--keep", action="store_true")
    args = parser.parse_args()
    os.makedirs(args.work, exist_ok=True)
    ffmpeg = shutil.which("ffmpeg") or "/opt/homebrew/bin/ffmpeg"
    load_start = os.getloadavg()
    lines: list[str] = []

    def emit(line: str) -> None:
        print(line)
        lines.append(line)

    emit("# editroom-mcp long-project export memory benchmark (Wave 4 X; the 60/300 s audio cases are the Wave 3 C scaling controls)")
    emit(f"# machine: {platform.platform()} / {os.cpu_count()} cpus / "
         f"{platform.machine()}")
    emit(f"# python {platform.python_version()}, ffmpeg {ffmpeg}")
    emit(f"# load_average_start: {load_start[0]:.2f} {load_start[1]:.2f} {load_start[2]:.2f}")
    emit("# metric: peak RSS sampled from `ps -o rss= -p <server pid>` every 20 ms "
         "(includes the editroom-mcp server process; MiB = KiB/1024)")
    emit("# command: python3 scripts/mcp-long-export.py --bin <editroom-mcp> --work <dir> --log <file>")

    wav60 = os.path.join(args.work, "tone-60s.wav")
    write_tone(wav60, 60.0)
    wav300 = os.path.join(args.work, "tone-300s.wav")
    write_tone(wav300, 300.0)
    wav1h = os.path.join(args.work, "tone-1h.wav")
    write_tone_ffmpeg(ffmpeg, wav1h, 3600.0)

    cases: list[tuple[str, str, dict]] = [
        ("video-1h-3tracks", video_room(), {
            "path": os.path.join(args.work, "video-1h.mp4"),
            "include_audio": False,
            "wait": True,
            "timeout_seconds": 600,
        }),
        ("audio-60s-1track", audio_room(wav60, 60.0, 1), {
            "path": os.path.join(args.work, "audio-60s-1t.wav"),
            "format": "audio", "wait": True, "timeout_seconds": 600,
        }),
        ("audio-300s-1track", audio_room(wav300, 300.0, 1), {
            "path": os.path.join(args.work, "audio-300s-1t.wav"),
            "format": "audio", "wait": True, "timeout_seconds": 600,
        }),
        ("audio-300s-2tracks", audio_room(wav300, 300.0, 2), {
            "path": os.path.join(args.work, "audio-300s-2t.wav"),
            "format": "audio", "wait": True, "timeout_seconds": 600,
        }),
        ("audio-1h-1track", audio_room(wav1h, 3600.0, 1), {
            "path": os.path.join(args.work, "audio-1h-1t.wav"),
            "format": "audio", "loudness": -14.0, "wait": True,
            "timeout_seconds": 600,
        }),
        ("audio-1h-2tracks", audio_room(wav1h, 3600.0, 2), {
            "path": os.path.join(args.work, "audio-1h-2t.wav"),
            "format": "audio", "loudness": -14.0, "wait": True,
            "timeout_seconds": 600,
        }),
        ("video-audio-1h-multitrack", video_audio_room(wav1h, 3600.0, 2, 2), {
            "path": os.path.join(args.work, "video-audio-1h.mp4"),
            "include_audio": True, "loudness": -14.0, "wait": True,
            "timeout_seconds": 600,
        }),
    ]
    results: list[dict] = []
    for name, room_text, export_args in cases:
        try:
            result = run_case(args.bin, args.work, name, room_text, export_args, ffmpeg)
            results.append(result)
            emit("RESULT_JSON " + json.dumps(result, sort_keys=True))
        except Exception as error:  # noqa: BLE001 - record and keep going
            emit(f"RESULT_ERROR {name}: {error}")

    by_name = {item["case"]: item for item in results}
    if "audio-60s-1track" in by_name and "audio-300s-1track" in by_name:
        d60 = by_name["audio-60s-1track"]["delta_rss_mib"]
        d300 = by_name["audio-300s-1track"]["delta_rss_mib"]
        ratio = round(d300 / d60, 2) if d60 > 0 else None
        emit(f"SCALE_JSON " + json.dumps({
            "audio_1track_300s_vs_60s_ratio": ratio,
            "expected_linear_ratio": 5.0,
            "audio_60s_delta_mib": d60,
            "audio_300s_delta_mib": d300,
        }, sort_keys=True))
    if "audio-300s-2tracks" in by_name and "audio-1h-2tracks" in by_name:
        d300 = by_name["audio-300s-2tracks"]["delta_rss_mib"]
        d1h = by_name["audio-1h-2tracks"]["delta_rss_mib"]
        d300_1 = by_name.get("audio-300s-1track", {}).get("delta_rss_mib")
        d1h_1 = by_name.get("audio-1h-1track", {}).get("delta_rss_mib")
        emit("LONG_JSON " + json.dumps({
            "audio_300s_2tracks_delta_mib": d300,
            "audio_1h_2tracks_delta_mib": d1h,
            "audio_1h_2tracks_peak_mib": by_name["audio-1h-2tracks"]["peak_rss_mib"],
            "audio_300s_to_1h_2tracks_ratio": round(d1h / d300, 2) if d300 > 0 else None,
            "audio_300s_1track_delta_mib": d300_1,
            "audio_1h_1track_delta_mib": d1h_1,
            "audio_1h_1track_peak_mib": by_name.get("audio-1h-1track", {}).get("peak_rss_mib"),
            "video_audio_1h_peak_mib": by_name.get("video-audio-1h-multitrack", {}).get("peak_rss_mib"),
            "video_audio_1h_delta_mib": by_name.get("video-audio-1h-multitrack", {}).get("delta_rss_mib"),
            "note": "Wave 3 baseline for the same plan: 300 s x 2 tracks delta 666.2 MiB, linear in "
                    "duration (projected 1 h x 2 tracks ~7994 MiB). Wave 4 streams the mix: the delta "
                    "is the 32 MiB interim store plus the windowed decoders and chunk buffers, "
                    "independent of duration (1 h x 2 tracks vs 300 s x 2 tracks).",
        }, sort_keys=True))

    load_end = os.getloadavg()
    emit(f"# load_average_end: {load_end[0]:.2f} {load_end[1]:.2f} {load_end[2]:.2f}")
    emit("# note: time figures are wall-clock under the load_average above; RSS is unaffected by CPU contention")
    os.makedirs(os.path.dirname(os.path.abspath(args.log)), exist_ok=True)
    with open(args.log, "w", encoding="utf-8") as handle:
        handle.write("\n".join(lines) + "\n")
    if not args.keep:
        shutil.rmtree(args.work, ignore_errors=True)
    return 0 if len(results) == len(cases) else 1


if __name__ == "__main__":
    sys.exit(main())
