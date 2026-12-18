#!/usr/bin/env python3
"""Local CLIP tagger for editroom-analysis (`analysis.taggerCmd`).

A contract-conforming command tagger: it reads the arguments the analysis
crate's default tagger template passes (`--input`, `--duration`, `--times`,
`--frames`) plus `--model-dir`, samples frames from the media file with
ffmpeg, runs a CLIP ViT-B/32 ONNX model (zero-shot against a fixed label set)
and prints `{"tags": [...]}` JSON on stdout. Diagnostics go to stderr only.

The model weights and the Python runtime are never part of this repository:
pass an external model directory holding the Xenova/clip-vit-base-patch32
files (tokenizer.json, preprocessor_config.json, onnx/model_quantized.onnx):

    python3 scripts/analysis-clip-tagger.py \
        --model-dir /Volumes/DataExt/tmp/models/clip/clip-vit-base-patch32 \
        --input clip.mov --duration 4.0 --times 0.50,1.50,2.50 --frames 3

Requires onnxruntime, tokenizers, numpy and Pillow, and `ffmpeg`/`ffprobe` on
PATH (or via --ffmpeg / --ffprobe). The exit code is non-zero with a one-line
reason on stderr when the model, a runtime module, ffprobe or frame
extraction fails, so the provider reports it as a `Provider` error instead of
silently guessing. Only a file that ffprobe confirms has no video stream
(audio-only) prints `{"tags": []}` and exits 0.
"""

import argparse
import io
import json
import os
import subprocess
import sys

PROVIDER = "clip-vit-base-patch32-q8"
IMAGE_EXTENSIONS = {
    "jpg",
    "jpeg",
    "png",
    "bmp",
    "webp",
    "heic",
    "heif",
    "tif",
    "tiff",
    "gif",
}

# (tag name, kind, prompt). Names follow the analysis crate's SceneTags
# vocabulary so its aliases ("city" -> cityscape, "ocean" -> beach, ...) work.
LABELS = [
    ("beach", "scene", "a photo of a beach"),
    ("ocean", "scene", "a photo of the ocean"),
    ("lake", "scene", "a photo of a lake or river"),
    ("mountain", "scene", "a photo of mountains"),
    ("forest", "scene", "a photo of a forest with trees"),
    ("desert", "scene", "a photo of a desert"),
    ("snow", "scene", "a photo of snow covered ground"),
    ("waterfall", "scene", "a photo of a waterfall"),
    ("cityscape", "scene", "a photo of a city skyline"),
    ("street", "scene", "a photo of a street or road"),
    ("building", "scene", "a photo of a building"),
    ("park", "scene", "a photo of a park or garden"),
    ("sunset sunrise", "scene", "a photo of a sunset or sunrise"),
    ("night sky", "scene", "a photo of the night sky or stars"),
    ("indoor", "scene", "a photo taken inside a room"),
    ("abstract", "scene", "an abstract graphic wallpaper with smooth gradients"),
    ("text", "scene", "a screenshot of text on a computer screen"),
    ("people", "person", "a photo of a person"),
    ("crowd", "person", "a photo of a group of people"),
    ("dog", "object", "a photo of a dog"),
    ("cat", "object", "a photo of a cat"),
    ("bird", "object", "a photo of a bird"),
    ("automobile", "object", "a photo of a car"),
    ("bicycle", "object", "a photo of a bicycle"),
    ("food", "object", "a photo of food on a plate"),
    ("flower", "object", "a photo of a flower"),
    ("foliage", "object", "a close-up photo of leaves and plants"),
    ("red", "other", "a photo that is mostly red"),
    ("blue", "other", "a photo that is mostly blue"),
    ("green", "other", "a photo that is mostly green"),
    ("yellow", "other", "a photo that is mostly yellow"),
    ("orange", "other", "a photo that is mostly orange"),
    ("purple", "other", "a photo that is mostly purple"),
    ("black", "other", "a photo that is mostly black and dark"),
    ("white", "other", "a photo that is mostly white and bright"),
    ("dark", "other", "a dark, low light photo"),
    ("bright", "other", "a bright, brightly lit photo"),
    ("colorful", "other", "a very colorful, vivid photo"),
]

# Keep tags whose best-frame probability reaches this value (softmax over
# LABELS), at most --top of them.
DEFAULT_THRESHOLD = 0.04
DEFAULT_TOP = 8


def log(message):
    print(f"clip-tagger: {message}", file=sys.stderr)


def parse_args():
    parser = argparse.ArgumentParser(description="CLIP tagger for editroom-analysis")
    parser.add_argument("--model-dir", required=True)
    parser.add_argument("--input", required=True)
    parser.add_argument("--duration", type=float, default=0.0)
    parser.add_argument("--times", default="")
    parser.add_argument("--frames", type=int, default=8)
    parser.add_argument("--top", type=int, default=DEFAULT_TOP)
    parser.add_argument("--threshold", type=float, default=DEFAULT_THRESHOLD)
    parser.add_argument("--ffmpeg", default="ffmpeg")
    parser.add_argument("--ffprobe", default="ffprobe")
    return parser.parse_args()


def softmax(values):
    import numpy as np

    shifted = values - values.max(axis=1, keepdims=True)
    exp = np.exp(shifted)
    return exp / exp.sum(axis=1, keepdims=True)


def preprocess(image):
    import numpy as np
    from PIL import Image

    image = image.convert("RGB")
    width, height = image.size
    if width <= 0 or height <= 0:
        raise ValueError("empty image")
    scale = 224.0 / min(width, height)
    resized = image.resize(
        (max(224, round(width * scale)), max(224, round(height * scale))),
        Image.Resampling.BICUBIC,
    )
    left = (resized.size[0] - 224) // 2
    top = (resized.size[1] - 224) // 2
    cropped = resized.crop((left, top, left + 224, top + 224))
    array = np.asarray(cropped, dtype=np.float32) / 255.0
    mean = np.array([0.48145466, 0.4578275, 0.40821073], dtype=np.float32)
    std = np.array([0.26862954, 0.26130258, 0.27577711], dtype=np.float32)
    array = (array - mean) / std
    return array.transpose(2, 0, 1)


def sample_times(duration, times_text, frames):
    explicit = []
    for part in times_text.split(","):
        part = part.strip()
        if not part:
            continue
        try:
            value = float(part)
        except ValueError:
            continue
        if value >= 0.0 and value == value and value not in (float("inf"), float("-inf")):
            explicit.append(value)
    if explicit:
        return explicit
    if duration and duration > 0.0:
        count = max(1, min(int(frames or 1), 20))
        return [duration * (index + 0.5) / count for index in range(count)]
    return []


def video_stream_present(path, ffprobe):
    """True when ffprobe finds a video stream; raises when ffprobe fails."""
    try:
        result = subprocess.run(
            [
                ffprobe,
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=index",
                "-of",
                "csv=p=0",
                path,
            ],
            capture_output=True,
            text=True,
        )
    except OSError as error:
        raise RuntimeError(
            f"ffprobe could not be started ({ffprobe}): {error}"
        ) from error
    if result.returncode != 0:
        detail = (result.stderr or result.stdout or "").strip()
        raise RuntimeError(
            f"ffprobe failed for {path} (exit {result.returncode}): "
            f"{detail or 'no diagnostic output'}"
        )
    return bool(result.stdout.strip())


def load_frames(args):
    """Returns [(time, PIL.Image)]; [] only for a confirmed audio-only file.

    Raises RuntimeError when ffprobe fails or when the file has a video
    stream but no frame could be extracted; the caller turns that into a
    non-zero exit with the reason on stderr.
    """
    path = args.input
    if not os.path.isfile(path):
        raise FileNotFoundError(f"input file not found: {path}")
    extension = path.rsplit(".", 1)[-1].lower() if "." in path else ""
    if extension in IMAGE_EXTENSIONS:
        from PIL import Image

        return [(0.0, Image.open(path))]
    if not video_stream_present(path, args.ffprobe):
        return []
    from PIL import Image

    times = sample_times(args.duration, args.times, args.frames)
    if not times:
        times = [0.0]
    frames = []
    failures = []
    for time in times:
        try:
            result = subprocess.run(
                [
                    args.ffmpeg,
                    "-v",
                    "error",
                    "-ss",
                    f"{time:.3f}",
                    "-i",
                    path,
                    "-frames:v",
                    "1",
                    "-f",
                    "image2pipe",
                    "-vcodec",
                    "png",
                    "-",
                ],
                capture_output=True,
            )
        except OSError as error:
            failures.append(f"{time:.2f}s: ffmpeg could not be started: {error}")
            continue
        if result.returncode != 0 or not result.stdout:
            detail = result.stderr.decode("utf-8", "replace").strip()
            failures.append(f"{time:.2f}s: {detail or f'exit {result.returncode}'}")
            continue
        frames.append((time, Image.open(io.BytesIO(result.stdout))))
    if not frames:
        detail = "; ".join(failures) if failures else "no sample times"
        raise RuntimeError(f"no frame could be extracted from {path}: {detail}")
    for failure in failures:
        log(f"skipped a frame at {failure}")
    return frames


def main():
    args = parse_args()
    # Probe the media first: audio-only files need no model at all, while
    # ffprobe failures and unreadable video fail loudly before any model work.
    try:
        frames = load_frames(args)
    except Exception as error:  # noqa: BLE001 - reported as a provider error
        log(str(error))
        return 1
    if not frames:
        # Confirmed audio-only (ffprobe found no video stream): nothing visual.
        json.dump({"tags": []}, sys.stdout)
        sys.stdout.write("\n")
        return 0

    model_dir = args.model_dir
    model_path = os.path.join(model_dir, "onnx", "model_quantized.onnx")
    tokenizer_path = os.path.join(model_dir, "tokenizer.json")
    if not os.path.isfile(model_path):
        log(f"CLIP model not found: {model_path} (pass --model-dir)")
        return 2
    if not os.path.isfile(tokenizer_path):
        log(f"CLIP tokenizer not found: {tokenizer_path}")
        return 2
    try:
        import numpy as np
        import onnxruntime as ort
        from tokenizers import Padding, Tokenizer, Truncation
    except ImportError as error:
        log(f"missing Python runtime module: {error} (needs onnxruntime, tokenizers, numpy, Pillow)")
        return 2

    try:
        tokenizer = Tokenizer.from_file(tokenizer_path)
        tokenizer.padding = Padding(length=77, pad_id=49407, pad_token="<|endoftext|>")
        tokenizer.truncation = Truncation(max_length=77)
        compiled = tokenizer.compile()
        encodings = compiled.encode_batch([prompt for _, _, prompt in LABELS])
        input_ids = np.array([encoding.ids for encoding in encodings], dtype=np.int64)
        attention_mask = np.array(
            [encoding.attention_mask for encoding in encodings], dtype=np.int64
        )
        pixels = np.stack([preprocess(image) for _, image in frames]).astype(np.float32)
        session = ort.InferenceSession(model_path, providers=["CPUExecutionProvider"])
        logits = session.run(
            ["logits_per_image"],
            {
                "input_ids": input_ids,
                "attention_mask": attention_mask,
                "pixel_values": pixels,
            },
        )[0]
    except Exception as error:  # noqa: BLE001 - reported as a provider error
        log(f"CLIP inference failed: {error}")
        return 1

    probabilities = softmax(np.asarray(logits, dtype=np.float32))
    times = [time for time, _ in frames]
    is_still = len(frames) == 1 and (frames[0][0] == 0.0) and args.duration <= 0.0
    duration_known = args.duration > 0.0
    tags = []
    for index, (name, kind, _prompt) in enumerate(LABELS):
        column = probabilities[:, index]
        best_frame = int(column.argmax())
        confidence = float(column[best_frame])
        if confidence < args.threshold:
            continue
        if duration_known and not is_still:
            floor = max(args.threshold, confidence * 0.5)
            at = [round(times[i], 2) for i in range(len(times)) if float(column[i]) >= floor]
        else:
            at = []
        tags.append(
            {
                "name": name,
                "confidence": round(confidence, 4),
                "times": at,
                "kind": kind,
                "source": PROVIDER,
            }
        )
    tags.sort(key=lambda tag: tag["confidence"], reverse=True)
    tags = tags[: max(1, args.top)]
    json.dump({"tags": tags}, sys.stdout)
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
