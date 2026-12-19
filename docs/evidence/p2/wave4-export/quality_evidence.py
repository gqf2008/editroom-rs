#!/usr/bin/env python3
"""Wave 4 X evidence: `quality` tiers and HEVC output.

Exports `.media/clip-a.mp4` (1280x720@30 H.264 + AAC) through a real
`editroom-mcp --http new --port 0` server at the four combinations of
codec (h264, hevc) x quality (high, web), then measures every output with
ffprobe / ffmpeg:

- video and audio stream bitrates and file size (does the tier change the
  encoder's rate control?),
- SSIM and PSNR of the exported picture against the source clip,
- a 320x180 frame sample (PNG) at t = 2 s,
- HEVC vs H.264: SSIM/PSNR between the two exports and the mean absolute
  pixel difference of decoded frames, plus the mp4 sample entry tag (hvc1).

    python3 docs/evidence/p2/wave4-export/quality_evidence.py \
        --bin <editroom-mcp> --clip .media/clip-a.mp4 \
        --work /Volumes/DataExt/tmp/wave4-export/quality \
        --png-dir docs/evidence/p2/wave4-export --log docs/evidence/p2/wave4-export/quality.log
"""

from __future__ import annotations

import argparse
import http.client
import json
import os
import platform
import re
import subprocess
import sys
import time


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
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=600)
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
        connection.close()
        if notification:
            return None
        parsed = json.loads(data) if data else None
        if response.status != 200 or parsed is None:
            raise RuntimeError(f"MCP HTTP {response.status}: {data[:200]!r}")
        if "error" in parsed:
            raise RuntimeError(f"MCP error: {parsed['error']}")
        return parsed

    def initialize(self) -> None:
        self.post("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                 "clientInfo": {"name": "quality-evidence", "version": "1"}})
        self.post("notifications/initialized", notification=True)

    def call(self, name: str, arguments: dict | None = None) -> tuple[bool, str, dict | None]:
        parsed = self.post("tools/call", {"name": name, "arguments": arguments or {}})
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


def wait_for_server(process: subprocess.Popen, stderr_path: str) -> int:
    pattern = re.compile(r"listening on http://127\.0\.0\.1:(\d+)/mcp")
    deadline = time.time() + 30
    while time.time() < deadline:
        if process.poll() is not None:
            with open(stderr_path, "r", encoding="utf-8", errors="replace") as handle:
                raise RuntimeError(f"server exited early: {handle.read()[:400]}")
        try:
            with open(stderr_path, "r", encoding="utf-8", errors="replace") as handle:
                match = pattern.search(handle.read())
        except FileNotFoundError:
            match = None
        if match:
            return int(match.group(1))
        time.sleep(0.05)
    raise RuntimeError("timed out waiting for the server")


def run(args: list[str]) -> str:
    result = subprocess.run(args, capture_output=True, text=True)
    return (result.stdout or "") + (result.stderr or "")


def probe(ffmpeg: str, path: str) -> dict:
    ffprobe = os.path.join(os.path.dirname(ffmpeg), "ffprobe")
    if not os.path.exists(ffprobe):
        ffprobe = "ffprobe"
    output = run([ffprobe, "-v", "error", "-show_entries",
                  "stream=codec_name,codec_tag_string,bit_rate,width,height,pix_fmt,sample_rate,channels",
                  "-show_entries", "format=size,bit_rate,duration", "-of", "json", path])
    return json.loads(output)


def ssim_psnr(ffmpeg: str, first: str, second: str) -> tuple[float | None, float | None]:
    ssim = None
    psnr = None
    text = run([ffmpeg, "-hide_banner", "-nostats", "-i", first, "-i", second,
                "-lavfi", "[0:v][1:v]ssim", "-f", "null", "-"])
    match = re.search(r"SSIM Y:.*?All:([0-9.]+)", text)
    if match:
        ssim = float(match.group(1))
    text = run([ffmpeg, "-hide_banner", "-nostats", "-i", first, "-i", second,
                "-lavfi", "[0:v][1:v]psnr", "-f", "null", "-"])
    match = re.search(r"PSNR y:.*?average:([0-9.inf]+)", text)
    if match:
        psnr = float(match.group(1)) if match.group(1) != "inf" else float("inf")
    return ssim, psnr


def frame_mae(ffmpeg: str, first: str, second: str, t: float, width: int = 1280, height: int = 720) -> float:
    outputs = []
    for path in (first, second):
        result = subprocess.run(
            [ffmpeg, "-hide_banner", "-loglevel", "error", "-ss", f"{t}", "-i", path,
             "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "-"],
            capture_output=True)
        outputs.append(result.stdout[:width * height])
    a, b = outputs
    if len(a) != len(b) or not a:
        return float("nan")
    return sum(abs(x - y) for x, y in zip(a, b)) / len(a)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--bin", required=True)
    parser.add_argument("--clip", required=True)
    parser.add_argument("--work", required=True)
    parser.add_argument("--png-dir", required=True)
    parser.add_argument("--log", required=True)
    args = parser.parse_args()
    os.makedirs(args.work, exist_ok=True)
    ffmpeg = os.environ.get("FFMPEG_BIN") or "/opt/homebrew/bin/ffmpeg"
    lines: list[str] = []

    def emit(line: str) -> None:
        print(line)
        lines.append(line)

    emit("# editroom-mcp export quality tiers and HEVC evidence (Wave 4 X)")
    emit(f"# machine: {platform.platform()} / {os.cpu_count()} cpus / {platform.machine()}")
    emit(f"# load_average: {os.getloadavg()[0]:.2f} {os.getloadavg()[1]:.2f} {os.getloadavg()[2]:.2f}")
    emit(f"# fixture: {os.path.basename(args.clip)} ({os.path.getsize(args.clip)} bytes)")

    stdout_path = os.path.join(args.work, "server.stdout")
    stderr_path = os.path.join(args.work, "server.stderr")
    with open(stdout_path, "wb") as out, open(stderr_path, "wb") as err:
        process = subprocess.Popen(
            [args.bin, "--http", "new", "--port", "0"],
            stdout=out, stderr=err, stdin=subprocess.DEVNULL,
        )
        try:
            port = wait_for_server(process, stderr_path)
            client = Client(port)
            client.initialize()
            failed, text, imported = client.call("import_media", {"paths": [args.clip]})
            if failed or not imported or not imported.get("imported"):
                raise RuntimeError(f"import failed: {text[:300]}")
            asset_id = imported["imported"][0]["id"]
            # 6 s starting at the clip's start, on its own video and audio tracks.
            failed, text, added = client.call("add_clip", {
                "asset_id": asset_id, "track": "V1", "duration": 6.0})
            if failed or not added:
                raise RuntimeError(f"add_clip failed: {text[:300]}")
            outputs: dict[str, str] = {}
            for codec in ("h264", "hevc"):
                for quality in ("high", "web"):
                    label = f"{codec}-{quality}"
                    out = os.path.join(args.work, f"{label}.mp4")
                    failed, text, exported = client.call("export", {
                        "path": out, "codec": codec, "quality": quality,
                        "height": 720, "include_audio": True, "overwrite": True,
                        "wait": True, "timeout_seconds": 240})
                    if failed:
                        emit(f"QUALITY_ERROR {json.dumps({'label': label, 'error': text[:300]})}")
                        continue
                    outputs[label] = out
                    info = probe(ffmpeg, out)
                    video = next((s for s in info["streams"] if s.get("codec_name") in ("h264", "hevc")), {})
                    audio = next((s for s in info["streams"] if s.get("codec_name") == "aac"), {})
                    ssim, psnr = ssim_psnr(ffmpeg, out, args.clip)
                    size = os.path.getsize(out)
                    png = os.path.join(args.png_dir, f"quality-{label}.png")
                    subprocess.run([ffmpeg, "-hide_banner", "-loglevel", "error", "-y",
                                    "-ss", "2", "-i", out, "-frames:v", "1",
                                    "-vf", "scale=320:180", png], check=True)
                    emit("QUALITY_JSON " + json.dumps({
                        "label": label,
                        "codec": video.get("codec_name"),
                        "sample_entry": video.get("codec_tag_string"),
                        "width": video.get("width"),
                        "height": video.get("height"),
                        "pix_fmt": video.get("pix_fmt"),
                        "encoder": exported.get("strategy"),
                        "settings_codec": exported.get("settings", {}).get("codec"),
                        "settings_quality": exported.get("settings", {}).get("quality"),
                        "not_applied": exported.get("settings", {}).get("not_applied"),
                        "video_bitrate_kbps": round(int(video.get("bit_rate", "0") or 0) / 1000),
                        "audio_bitrate_kbps": round(int(audio.get("bit_rate", "0") or 0) / 1000),
                        "format_bitrate_kbps": round(int(info["format"].get("bit_rate", "0") or 0) / 1000),
                        "size_bytes": size,
                        "duration": round(float(info["format"].get("duration", "0")), 3),
                        "ssim_vs_source": ssim,
                        "psnr_vs_source": psnr,
                        "png": os.path.basename(png),
                    }, sort_keys=True))
            # HEVC vs H.264 pixel consistency (same tier and across tiers).
            pairs = [("h264-high", "hevc-high"), ("h264-web", "hevc-web"),
                     ("h264-high", "h264-web"), ("hevc-high", "hevc-web"),
                     ("h264-high", "hevc-web")]
            for a_name, b_name in pairs:
                a, b = outputs.get(a_name), outputs.get(b_name)
                if not a or not b:
                    continue
                ssim, psnr = ssim_psnr(ffmpeg, a, b)
                mae = {str(t): round(frame_mae(ffmpeg, a, b, t), 3) for t in (0.0, 2.0, 4.0)}
                emit("PAIR_JSON " + json.dumps({
                    "a": a_name, "b": b_name, "ssim": ssim, "psnr": psnr,
                    "frame_mae_gray_8bit": mae,
                }, sort_keys=True))
        finally:
            process.terminate()
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)
    os.makedirs(os.path.dirname(os.path.abspath(args.log)), exist_ok=True)
    with open(args.log, "w", encoding="utf-8") as handle:
        handle.write("\n".join(lines) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
