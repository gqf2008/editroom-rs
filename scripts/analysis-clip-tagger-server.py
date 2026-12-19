#!/usr/bin/env python3
"""Loopback HTTP server for the local CLIP tagger (`analysis.taggerUrl`).

The analysis crate's `ExternalCmdTagger` can reach a local endpoint instead
of spawning a command per asset: it POSTs
`{"path": ..., "duration": ..., "times": [...], "frames": N}` as JSON and
reads `{"tags": [...]}` back. This server answers that contract with the same
model and label set as `scripts/analysis-clip-tagger.py`, loading the CLIP
model once so per-asset calls do not pay the 1-2 s start-up each time.

    /path/to/clip-venv/bin/python scripts/analysis-clip-tagger-server.py \
        --model-dir /Volumes/DataExt/tmp/models/clip/clip-vit-base-patch32 \
        --port 18080
    # then in the settings file:  "analysis.taggerUrl": "http://127.0.0.1:18080/tag"

Only loopback binds are accepted (127.0.0.1, localhost, ::1). Diagnostics go
to stderr only; stdout stays empty. Exit code 2 when the model or the Python
runtime is missing (checked before listening), 1 on a bind error.
"""

import argparse
import importlib.util
import json
import os
import socket
import sys

sys.dont_write_bytecode = True  # do not leave scripts/__pycache__ in the repo
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

HERE = os.path.dirname(os.path.abspath(__file__))
MAX_REQUEST_BYTES = 64 * 1024
LOOPBACK_HOSTS = {"127.0.0.1", "localhost", "::1"}


def log(message):
    print(f"clip-tagger-server: {message}", file=sys.stderr, flush=True)


def load_tagger_module():
    """Imports `analysis-clip-tagger.py` (the file name has dashes)."""
    path = os.path.join(HERE, "analysis-clip-tagger.py")
    spec = importlib.util.spec_from_file_location("analysis_clip_tagger", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class IPv6ThreadingHTTPServer(ThreadingHTTPServer):
    address_family = socket.AF_INET6


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description="Loopback HTTP tagger server")
    parser.add_argument("--model-dir", required=True)
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=18080)
    parser.add_argument("--top", type=int, default=8)
    parser.add_argument("--threshold", type=float, default=None,
                        help="content-label threshold (default: the tagger's DEFAULT_THRESHOLD)")
    parser.add_argument("--attribute-threshold", type=float, default=None,
                        help="colour/light threshold (default: the tagger's DEFAULT_ATTRIBUTE_THRESHOLD)")
    parser.add_argument("--ffmpeg", default="ffmpeg")
    parser.add_argument("--ffprobe", default="ffprobe")
    return parser.parse_args(argv)


def parse_request(
    body, model, tagger, default_threshold, default_attribute_threshold, top, ffmpeg, ffprobe
):
    """Validates the POST body and returns the tag document."""
    if not isinstance(body, dict):
        raise ValueError("request body must be a JSON object")
    path = body.get("path")
    if not isinstance(path, str) or not path:
        raise ValueError("`path` must be a non-empty string")
    duration = body.get("duration")
    if duration is not None and not isinstance(duration, (int, float)):
        raise ValueError("`duration` must be a number or null")
    duration = float(duration) if duration is not None else 0.0
    if duration != duration or duration in (float("inf"), float("-inf")):
        raise ValueError("`duration` must be finite")
    times = body.get("times") or []
    if not isinstance(times, list) or not all(
        isinstance(value, (int, float)) for value in times
    ):
        raise ValueError("`times` must be a list of numbers")
    times_text = ",".join(f"{float(value):.3f}" for value in times)
    frames = body.get("frames") or 8
    if not isinstance(frames, int) or frames < 1:
        raise ValueError("`frames` must be a positive integer")
    threshold = body.get("threshold")
    if threshold is None:
        threshold = default_threshold
    if not isinstance(threshold, (int, float)):
        raise ValueError("`threshold` must be a number")
    attribute_threshold = body.get("attribute_threshold")
    if attribute_threshold is None:
        attribute_threshold = default_attribute_threshold
    if not isinstance(attribute_threshold, (int, float)):
        raise ValueError("`attribute_threshold` must be a number")
    loaded = tagger.load_frames(
        path, duration, times_text, min(frames, 20), ffmpeg, ffprobe
    )
    if not loaded:
        return {"tags": []}, 0
    # Same two thresholds as the command tagger: colour/light labels use
    # `attribute_threshold`, content labels `threshold`.
    tags, _probabilities = tagger.tag_frames(
        model, loaded, duration, float(threshold), top,
        attribute_threshold=float(attribute_threshold),
    )
    return {"tags": tags}, len(loaded)


def make_handler(tagger, model, args, default_threshold, default_attribute_threshold):
    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, fmt, *values):  # noqa: A003 - BaseHTTPRequestHandler hook
            log("http: " + fmt % values)

        def send_json(self, status, document):
            payload = json.dumps(document, ensure_ascii=False).encode("utf-8")
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(payload)
            self.close_connection = True

        def do_GET(self):  # noqa: N802 - BaseHTTPRequestHandler hook
            self.send_json(
                200,
                {
                    "ok": True,
                    "label_set": tagger.LABEL_SET_VERSION,
                    "labels": len(tagger.LABELS),
                    "attribute_labels": [
                        name for name, kind, _ in tagger.LABELS if kind in tagger.ATTRIBUTE_KINDS
                    ],
                    "threshold": default_threshold,
                    "attribute_threshold": default_attribute_threshold,
                },
            )

        def do_POST(self):  # noqa: N802 - BaseHTTPRequestHandler hook
            started = time.monotonic()
            try:
                length = int(self.headers.get("Content-Length") or "0")
            except ValueError:
                self.send_json(400, {"error": "bad Content-Length"})
                return
            if length <= 0 or length > MAX_REQUEST_BYTES:
                self.send_json(413, {"error": f"request body must be 1..{MAX_REQUEST_BYTES} bytes"})
                return
            raw = self.rfile.read(length)
            try:
                body = json.loads(raw.decode("utf-8"))
                document, frame_count = parse_request(
                    body,
                    model,
                    tagger,
                    default_threshold,
                    default_attribute_threshold,
                    args.top,
                    args.ffmpeg,
                    args.ffprobe,
                )
            except Exception as error:  # noqa: BLE001 - reported to the client
                log(f"POST {self.path} failed: {error}")
                self.send_json(500, {"error": str(error)})
                return
            elapsed = (time.monotonic() - started) * 1000.0
            log(
                f"POST {self.path} frames={frame_count} tags={len(document['tags'])} "
                f"in {elapsed:.0f} ms"
            )
            self.send_json(200, document)

    return Handler


def main(argv=None):
    args = parse_args(argv)
    host = args.host.lower()
    if host == "localhost":
        host = "127.0.0.1"
    if host not in LOOPBACK_HOSTS:
        log(f"refusing to bind non-loopback host {args.host!r} (use 127.0.0.1 or ::1)")
        return 2
    # ThreadingHTTPServer is AF_INET by default; ::1 needs the IPv6 family.
    server_class = IPv6ThreadingHTTPServer if host == "::1" else ThreadingHTTPServer
    try:
        tagger = load_tagger_module()
    except Exception as error:  # noqa: BLE001 - reported before listening
        log(f"could not load scripts/analysis-clip-tagger.py: {error}")
        return 2
    model = tagger.ClipModel(args.model_dir)
    missing = model.missing()
    if missing:
        log(missing)
        return 2
    default_threshold = (
        args.threshold if args.threshold is not None else tagger.DEFAULT_THRESHOLD
    )
    default_attribute_threshold = (
        args.attribute_threshold
        if args.attribute_threshold is not None
        else tagger.DEFAULT_ATTRIBUTE_THRESHOLD
    )
    try:
        model.load()
    except tagger.RuntimeMissing as error:
        log(str(error))
        return 2
    except RuntimeError as error:
        log(str(error))
        return 1
    log(
        f"model loaded: {model.model_path} labels={len(tagger.LABELS)} label_set={tagger.LABEL_SET_VERSION} "
        f"threshold={default_threshold} attribute_threshold={default_attribute_threshold}"
    )
    address = (host, args.port)
    try:
        server = server_class(
            address,
            make_handler(tagger, model, args, default_threshold, default_attribute_threshold),
        )
    except OSError as error:
        log(f"could not bind {host}:{args.port}: {error}")
        return 1
    bound_host, bound_port = server.server_address[:2]
    log(f"listening on http://{bound_host}:{bound_port}/tag (POST JSON, GET = health)")
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
