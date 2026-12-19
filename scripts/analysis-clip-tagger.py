#!/usr/bin/env python3
"""Local CLIP tagger for editroom-analysis (`analysis.taggerCmd`).

A contract-conforming command tagger: it reads the arguments the analysis
crate's default tagger template passes (`--input`, `--duration`, `--times`,
`--frames`) plus `--model-dir`, samples frames from the media file with
ffmpeg, runs a CLIP ViT-B/32 ONNX model (zero-shot over the label set below)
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

`--dump-scores` prints the full probability vector of every label per frame
(`{"scores": [{"time": t, "labels": {name: p}}]}`) for the evaluation script
(`scripts/analysis-clip-eval.py`); `scripts/analysis-clip-tagger-server.py`
serves the same model over loopback HTTP (`analysis.taggerUrl`).
"""

import argparse
import io
import json
import os
import subprocess
import sys

PROVIDER = "clip-vit-base-patch32-q8"
# Bumped whenever LABELS or the prompt of a label changes: cached tags carry
# it in `source`, and the provider's cache key also hashes this script.
LABEL_SET_VERSION = "wave4.2"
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

# (tag name, kind, prompt). Names are the labels of the original's Vision
# vocabulary that `AssetTags`' alias table maps everyday search words onto
# ("city" -> cityscape, "car" -> automobile, "person" -> people, "sunset" ->
# sunset sunrise, "plants" -> foliage, ...), plus the video-search staples
# the Wave 3 set already had (scenes, dominant colours, light, text). Kind:
# scene / object / person / other. Labels the original lists but CLIP cannot
# see reliably (faces, smiles, laughter, "excitement") are left out.
LABELS = [
    # --- places -----------------------------------------------------------
    ("beach", "scene", "a photo of a beach"),
    ("ocean", "scene", "a photo of the open ocean or sea"),
    ("lake", "scene", "a photo of a lake"),
    ("river", "scene", "a photo of a river or stream"),
    ("waterfall", "scene", "a photo of a waterfall"),
    ("mountain", "scene", "a photo of mountains"),
    ("forest", "scene", "a photo of a forest with trees"),
    ("desert", "scene", "a photo of a desert"),
    ("snow", "scene", "a photo of snow covered ground"),
    ("park", "scene", "a photo of a park or garden"),
    ("field", "scene", "a photo of a grassy field or meadow"),
    ("farmland", "scene", "a photo of farmland or countryside"),
    ("camping", "scene", "a photo of a campsite with a tent"),
    ("swimming pool", "scene", "a photo of a swimming pool"),
    ("cityscape", "scene", "a photo of a city skyline"),
    ("street", "scene", "a photo of a street or road"),
    ("building", "scene", "a photo of a building"),
    ("indoor", "scene", "a photo taken inside a room"),
    ("stadium", "scene", "a photo of a stadium or sports arena"),
    ("amusement park", "scene", "a photo of an amusement park with rides"),
    ("restaurant", "scene", "a photo inside a restaurant or cafe"),
    ("museum", "scene", "a photo inside a museum or art gallery"),
    ("airport", "scene", "a photo of an airport or airplane cabin"),
    ("sunset sunrise", "scene", "a photo of a sunset or sunrise"),
    ("night sky", "scene", "a photo of the night sky or stars"),
    ("night", "scene", "a photo of a city at night with lights"),
    # --- people and events --------------------------------------------------
    ("people", "person", "a photo of a person"),
    ("crowd", "person", "a photo of a crowd of people"),
    ("child", "person", "a photo of a child"),
    ("selfie", "person", "a selfie photo of a person looking at the camera"),
    ("wedding", "person", "a photo of a wedding ceremony or bride"),
    ("graduation", "person", "a photo of a graduation ceremony"),
    ("celebration", "person", "a photo of a birthday party or celebration"),
    ("concert", "person", "a photo of a concert with stage lights"),
    ("microphone", "person", "a photo of a person speaking into a microphone"),
    ("musical instrument", "object", "a photo of a guitar, piano or drum kit"),
    ("dancing", "person", "a photo of people dancing"),
    ("sport", "person", "a photo of a sports game in progress"),
    ("soccer", "person", "a photo of a soccer or football match"),
    ("basketball", "person", "a photo of a basketball game"),
    ("skateboarding", "person", "a photo of a person skateboarding"),
    ("cycling", "person", "a photo of a person riding a bicycle"),
    ("hiking", "person", "a photo of people hiking on a trail"),
    ("swimming", "person", "a photo of people swimming"),
    ("surfing", "person", "a photo of a surfer riding a wave"),
    ("skiing", "person", "a photo of a person skiing or snowboarding on snow"),
    ("yoga", "person", "a photo of a person doing yoga or a workout"),
    # --- animals and vehicles ------------------------------------------------
    ("dog", "object", "a photo of a dog"),
    ("cat", "object", "a photo of a cat"),
    ("bird", "object", "a photo of a bird"),
    ("horse", "object", "a photo of a horse"),
    ("automobile", "object", "a photo of a car"),
    ("bus", "object", "a photo of a bus"),
    ("truck", "object", "a photo of a truck"),
    ("motorcycle", "object", "a photo of a motorcycle"),
    ("bicycle", "object", "a photo of a bicycle"),
    ("boat", "object", "a photo of a boat or ship on water"),
    ("aircraft", "object", "a photo of an airplane"),
    ("train", "object", "a photo of a train"),
    ("helicopter", "object", "a photo of a helicopter"),
    # --- objects --------------------------------------------------------------
    ("food", "object", "a photo of food on a plate"),
    ("cake", "object", "a photo of a birthday cake"),
    ("drink", "object", "a photo of a drink in a glass or a cocktail"),
    ("flower", "object", "a photo of a flower"),
    ("foliage", "object", "a close-up photo of leaves and plants"),
    ("laptop", "object", "a photo of a laptop computer"),
    ("smartphone", "object", "a photo of a person holding a smartphone"),
    ("clock", "object", "a photo of a clock"),
    ("toy", "object", "a photo of toys or a teddy bear"),
    ("makeup", "object", "a photo of cosmetics and makeup products"),
    # --- abstract / text / light / colour ------------------------------------
    ("abstract", "other", "an abstract graphic wallpaper with smooth gradients"),
    ("text", "other", "a screenshot of text on a computer screen"),
    ("logo", "other", "a logo or icon on a plain background"),
    ("dark", "light", "a very dark, underexposed photo"),
    ("bright", "light", "a very bright, overexposed photo"),
    ("colorful", "light", "a colorful image with many saturated colors"),
    ("black and white", "light", "a black and white photograph"),
    ("red", "colour", "a red image"),
    ("blue", "colour", "a blue image"),
    ("green", "colour", "a green image"),
    ("yellow", "colour", "a yellow image"),
    ("orange", "colour", "an orange image"),
    ("purple", "colour", "a purple image"),
    ("pink", "colour", "a pink image"),
    ("black", "colour", "a black image"),
    ("white", "colour", "a white image"),
    ("grey", "colour", "a grey image"),
]

# Scoring is a two-group softmax over the CLIP logits: content labels
# (scene / object / person / abstract / text / logo) compete among themselves,
# and attribute labels (colour / light) compete among themselves, so a strong
# content label cannot squeeze "blue" or "dark" out of the tag list. A tag is
# kept when its best frame reaches the group's threshold, at most --top tags.
# The defaults are the Wave 4 evaluation's recommendation on a 30-image
# labelled set (docs/evidence/p2/wave4-analysis/REPORT.md §3).
DEFAULT_THRESHOLD = 0.20
DEFAULT_ATTRIBUTE_THRESHOLD = 0.40
DEFAULT_TOP = 8
LABEL_NAMES = [name for name, _, _ in LABELS]
ATTRIBUTE_KINDS = {"colour", "light"}
# CLIP's logit scale: `logits_per_image` = logit_scale * cosine_similarity.
LOGIT_SCALE = 100.0


def log(message):
    print(f"clip-tagger: {message}", file=sys.stderr)


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description="CLIP tagger for editroom-analysis")
    parser.add_argument("--model-dir", required=True)
    parser.add_argument("--input", required=True)
    parser.add_argument("--duration", type=float, default=0.0)
    parser.add_argument("--times", default="")
    parser.add_argument("--frames", type=int, default=8)
    parser.add_argument("--top", type=int, default=DEFAULT_TOP)
    parser.add_argument("--threshold", type=float, default=DEFAULT_THRESHOLD)
    parser.add_argument(
        "--attribute-threshold", type=float, default=DEFAULT_ATTRIBUTE_THRESHOLD
    )
    parser.add_argument("--ffmpeg", default="ffmpeg")
    parser.add_argument("--ffprobe", default="ffprobe")
    parser.add_argument(
        "--dump-scores",
        action="store_true",
        help="print every label's probability per frame instead of tags",
    )
    return parser.parse_args(argv)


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


def load_frames(path, duration, times_text, frames, ffmpeg, ffprobe):
    """Returns [(time, PIL.Image)]; [] only for a confirmed audio-only file.

    Raises RuntimeError when ffprobe fails or when the file has a video
    stream but no frame could be extracted; the caller turns that into a
    non-zero exit with the reason on stderr.
    """
    if not os.path.isfile(path):
        raise FileNotFoundError(f"input file not found: {path}")
    extension = path.rsplit(".", 1)[-1].lower() if "." in path else ""
    if extension in IMAGE_EXTENSIONS:
        from PIL import Image

        return [(0.0, Image.open(path))]
    if not video_stream_present(path, ffprobe):
        return []
    from PIL import Image

    times = sample_times(duration, times_text, frames)
    if not times:
        times = [0.0]
    extracted = []
    failures = []
    for time in times:
        try:
            result = subprocess.run(
                [
                    ffmpeg,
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
        extracted.append((time, Image.open(io.BytesIO(result.stdout))))
    if not extracted:
        detail = "; ".join(failures) if failures else "no sample times"
        raise RuntimeError(f"no frame could be extracted from {path}: {detail}")
    for failure in failures:
        log(f"skipped a frame at {failure}")
    return extracted


class RuntimeMissing(RuntimeError):
    """The Python ML runtime is not installed beside this script."""


class ClipModel:
    """The loaded CLIP text/image tower pair: encodes the label prompts once."""

    def __init__(self, model_dir):
        self.model_dir = model_dir
        self.model_path = os.path.join(model_dir, "onnx", "model_quantized.onnx")
        self.tokenizer_path = os.path.join(model_dir, "tokenizer.json")
        self.session = None
        self.text_inputs = None

    def missing(self):
        """None when the weights and tokenizer exist, else the reason."""
        if not os.path.isfile(self.model_path):
            return f"CLIP model not found: {self.model_path} (pass --model-dir)"
        if not os.path.isfile(self.tokenizer_path):
            return f"CLIP tokenizer not found: {self.tokenizer_path}"
        return None

    def load(self):
        if self.session is not None:
            return
        try:
            import numpy as np
            import onnxruntime as ort
            from tokenizers import Padding, Tokenizer, Truncation
        except ImportError as error:
            raise RuntimeMissing(
                f"missing Python runtime module: {error} "
                "(needs onnxruntime, tokenizers, numpy, Pillow)"
            ) from error
        try:
            tokenizer = Tokenizer.from_file(self.tokenizer_path)
            tokenizer.padding = Padding(length=77, pad_id=49407, pad_token="<|endoftext|>")
            tokenizer.truncation = Truncation(max_length=77)
            compiled = tokenizer.compile()
            encodings = compiled.encode_batch([prompt for _, _, prompt in LABELS])
            input_ids = np.array([encoding.ids for encoding in encodings], dtype=np.int64)
            attention_mask = np.array(
                [encoding.attention_mask for encoding in encodings], dtype=np.int64
            )
            self.session = ort.InferenceSession(
                self.model_path, providers=["CPUExecutionProvider"]
            )
            self.text_inputs = {"input_ids": input_ids, "attention_mask": attention_mask}
        except Exception as error:  # noqa: BLE001 - reported as a provider error
            raise RuntimeError(f"CLIP inference failed: {error}") from error

    def scores(self, images):
        """(probabilities, cosine) for each PIL image: arrays [frames, labels].

        `probabilities` is the softmax over LABELS of the CLIP logits
        (`logits_per_image`); `cosine` is the image-text cosine similarity
        behind them (the exported CLIP scales the logits by 100).

        Images are run **one per call**: the quantized ONNX graph quantizes
        activations dynamically over each tensor, so a batch's scores depend
        slightly on which other images share the batch (measured: 0.3184 vs
        0.3071 cosine for the same image in two batch compositions). One
        image per call makes a frame's tags independent of what else was
        scored in the same process (CLI, evaluation and HTTP server agree).
        """
        import numpy as np

        self.load()
        rows = []
        try:
            for image in images:
                pixels = np.stack([preprocess(image)]).astype(np.float32)
                logits = np.asarray(
                    self.session.run(
                        ["logits_per_image"],
                        {**self.text_inputs, "pixel_values": pixels},
                    )[0],
                    dtype=np.float32,
                )
                rows.append(logits[0])
        except Exception as error:  # noqa: BLE001 - reported as a provider error
            raise RuntimeError(f"CLIP inference failed: {error}") from error
        logits = np.stack(rows)
        return softmax(logits), logits / LOGIT_SCALE

    def probabilities(self, images):
        return self.scores(images)[0]

    def grouped_probabilities(self, cosines):
        """Two-group softmax from `cosine`: content group, attribute group."""
        import numpy as np

        logits = np.asarray(cosines, dtype=np.float32) * LOGIT_SCALE
        out = np.zeros_like(logits)
        groups = (
            [i for i, (_, kind, _) in enumerate(LABELS) if kind not in ATTRIBUTE_KINDS],
            [i for i, (_, kind, _) in enumerate(LABELS) if kind in ATTRIBUTE_KINDS],
        )
        for group in groups:
            picked = logits[:, group]
            shifted = picked - picked.max(axis=1, keepdims=True)
            exp = np.exp(shifted)
            out[:, group] = exp / exp.sum(axis=1, keepdims=True)
        return out


def build_tags(
    probabilities, times, threshold, top, duration_known, is_still, attribute_threshold=None
):
    """Turns a [frames, labels] grouped-probability array into tags.

    A label is kept when its best frame reaches its group's threshold
    (`threshold` for content labels, `attribute_threshold` for colour and
    light); `times` lists the frames where it scores at least half of that
    best (above the threshold) so a tag can be located inside a video.
    """
    if attribute_threshold is None:
        attribute_threshold = threshold
    tags = []
    for index, (name, kind, _prompt) in enumerate(LABELS):
        column = probabilities[:, index]
        best_frame = int(column.argmax())
        confidence = float(column[best_frame])
        limit = attribute_threshold if kind in ATTRIBUTE_KINDS else threshold
        if confidence < limit:
            continue
        if duration_known and not is_still:
            floor = max(limit, confidence * 0.5)
            at = [round(times[i], 2) for i in range(len(times)) if float(column[i]) >= floor]
        else:
            at = []
        tags.append(
            {
                "name": name,
                "confidence": round(confidence, 4),
                "times": at,
                "kind": kind if kind not in ATTRIBUTE_KINDS else "other",
                "source": PROVIDER,
            }
        )
    tags.sort(key=lambda tag: tag["confidence"], reverse=True)
    return tags[: max(1, top)]


def tag_frames(model, frames, duration, threshold, top, attribute_threshold=None):
    """Tags for already-loaded `frames` (shared with the HTTP server)."""
    times = [time for time, _ in frames]
    _probabilities, cosines = model.scores([image for _, image in frames])
    grouped = model.grouped_probabilities(cosines)
    is_still = len(frames) == 1 and frames[0][0] == 0.0 and duration <= 0.0
    return (
        build_tags(
            grouped,
            times,
            threshold,
            top,
            duration > 0.0,
            is_still,
            attribute_threshold=attribute_threshold,
        ),
        grouped,
    )


def emit(document):
    json.dump(document, sys.stdout)
    sys.stdout.write("\n")


def main(argv=None):
    args = parse_args(argv)
    # Probe the media first: audio-only files need no model at all, while
    # ffprobe failures and unreadable video fail loudly before any model work.
    try:
        frames = load_frames(
            args.input, args.duration, args.times, args.frames, args.ffmpeg, args.ffprobe
        )
    except Exception as error:  # noqa: BLE001 - reported as a provider error
        log(str(error))
        return 1
    if not frames:
        # Confirmed audio-only (ffprobe found no video stream): nothing visual.
        emit({"tags": []})
        return 0

    model = ClipModel(args.model_dir)
    missing = model.missing()
    if missing:
        log(missing)
        return 2
    try:
        if args.dump_scores:
            probabilities, cosines = model.scores([image for _, image in frames])
            grouped = model.grouped_probabilities(cosines)
            tags = []
        else:
            tags, grouped = tag_frames(
                model,
                frames,
                args.duration,
                args.threshold,
                args.top,
                attribute_threshold=args.attribute_threshold,
            )
            probabilities, cosines = grouped, None
    except RuntimeMissing as error:
        log(str(error))
        return 2
    except RuntimeError as error:
        log(str(error))
        return 1
    if args.dump_scores:
        emit(
            {
                "label_set": LABEL_SET_VERSION,
                "labels": LABEL_NAMES,
                "scores": [
                    {
                        "time": time,
                        "grouped": {
                            LABEL_NAMES[i]: round(float(row[i]), 6)
                            for i in range(len(LABEL_NAMES))
                        },
                        "probability": {
                            LABEL_NAMES[i]: round(float(flat[i]), 6)
                            for i in range(len(LABEL_NAMES))
                        },
                        "cosine": {
                            LABEL_NAMES[i]: round(float(cos[i]), 4)
                            for i in range(len(LABEL_NAMES))
                        },
                    }
                    for time, row, flat, cos in zip(
                        (time for time, _ in frames), grouped, probabilities, cosines
                    )
                ],
            }
        )
        return 0
    emit({"tags": tags})
    return 0


if __name__ == "__main__":
    sys.exit(main())
