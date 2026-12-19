#!/usr/bin/env python3
"""Accuracy and threshold evaluation of the CLIP tagger over a labelled set.

    /path/to/clip-venv/bin/python scripts/analysis-clip-eval.py \
        --model-dir /Volumes/DataExt/tmp/models/clip/clip-vit-base-patch32 \
        --ground-truth docs/evidence/p2/wave4-analysis/clip-labels/ground-truth.json \
        --media-dir /Volumes/DataExt/tmp/analysis-bench/clip-eval \
        --out docs/evidence/p2/wave4-analysis/clip-eval.json

The ground-truth file (committed; images and model weights never are) lists
each image with its labels from the tagger's label set:

  source "desktop:<name>"   the macOS Desktop Pictures thumbnail of that name,
                            converted to a 640 px JPEG with `sips` on demand
  source "synthetic:<spec>" generated with Pillow (`solid:RRGGBB`,
                            `gradient:RRGGBB:RRGGBB`, `text`)

Every image is scored once with the full label set (the tagger's
`ClipModel.probabilities`), then the threshold sweep treats the scores
offline: a label is predicted when its probability is at least the
threshold. Reported per threshold: micro / macro precision, recall and F1
over (image, label) pairs, the mean number of tags per image, and the share
of images with at least one true label predicted. Top-1 accuracy is whether
the highest-probability label is one of the image's labels. The script exits
non-zero when a ground-truth label is not in the tagger's label set.
"""

import argparse
import importlib.util
import json
import os
import subprocess
import sys

sys.dont_write_bytecode = True  # do not leave scripts/__pycache__ in the repo

HERE = os.path.dirname(os.path.abspath(__file__))
DESKTOP_THUMBNAILS = "/System/Library/Desktop Pictures/.thumbnails"
# Two scoring rules are evaluated over the same scores:
#   probability  softmax over all labels of the CLIP logits (what the tagger
#                emits today; a label wins over the others)
#   cosine       per-label image/text cosine similarity (independent of the
#                other labels; the CLIP logits divided by the logit scale)
THRESHOLDS = [0.01, 0.02, 0.03, 0.04, 0.05, 0.06, 0.08, 0.10, 0.12, 0.15, 0.20, 0.25, 0.30, 0.40]
COSINE_THRESHOLDS = [round(0.12 + 0.01 * i, 2) for i in range(24)]
# Grouped scoring: softmax among the content labels (scene/object/person and
# abstract/text/logo) and, separately, among the attribute labels (colour and
# light), so a winning content label cannot squeeze "blue" or "dark" out.
GROUPED_CONTENT = [0.04, 0.06, 0.08, 0.10, 0.12, 0.15, 0.20]
GROUPED_ATTRIBUTE = [0.10, 0.15, 0.20, 0.25, 0.30, 0.35, 0.40, 0.50, 0.60]
ATTRIBUTE_KINDS = {"colour", "light"}


def attribute_kinds_labels(labels, attribute_names):
    return attribute_names


def grouped_scores(tagger, cosines):
    """Two-group softmax probabilities from the cosine similarities."""
    import numpy as np

    logits = np.asarray(cosines, dtype=np.float32) * tagger.LOGIT_SCALE
    content = [i for i, (_, kind, _) in enumerate(tagger.LABELS) if kind not in ATTRIBUTE_KINDS]
    attribute = [i for i, (_, kind, _) in enumerate(tagger.LABELS) if kind in ATTRIBUTE_KINDS]
    out = np.zeros_like(logits)
    for group in (content, attribute):
        picked = logits[:, group]
        shifted = picked - picked.max(axis=1, keepdims=True)
        exp = np.exp(shifted)
        out[:, group] = exp / exp.sum(axis=1, keepdims=True)
    return out


def load_tagger_module():
    path = os.path.join(HERE, "analysis-clip-tagger.py")
    spec = importlib.util.spec_from_file_location("analysis_clip_tagger", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def hex_to_rgb(text):
    text = text.lstrip("#")
    if len(text) != 6:
        raise ValueError(f"bad colour {text!r}")
    return tuple(int(text[i : i + 2], 16) for i in (0, 2, 4))


def materialise(entry, media_dir):
    """Path of the image for `entry`, creating it if needed; None if absent."""
    target = os.path.join(media_dir, entry["id"] + ".jpg")
    if os.path.isfile(target):
        return target
    source = entry["source"]
    if source.startswith("desktop:"):
        name = source[len("desktop:") :]
        heic = os.path.join(DESKTOP_THUMBNAILS, name + ".heic")
        if not os.path.isfile(heic):
            return None
        result = subprocess.run(
            ["sips", "-s", "format", "jpeg", "-Z", "640", heic, "--out", target],
            capture_output=True,
        )
        return target if result.returncode == 0 and os.path.isfile(target) else None
    if source == "synthetic:text":
        from PIL import Image, ImageDraw

        image = Image.new("RGB", (640, 400), (250, 250, 250))
        draw = ImageDraw.Draw(image)
        lines = [
            "Editroom release notes",
            "1. Import a clip and drop it on the timeline.",
            "2. Trim, colour correct and add titles.",
            "3. Export with the local encoder.",
            "Transcription and tags stay on this machine.",
        ]
        for index, line in enumerate(lines):
            draw.text((24, 24 + index * 44), line, fill=(20, 20, 20))
            draw.line((24, 44 + index * 44, 600, 44 + index * 44), fill=(140, 140, 140))
        image.save(target, "JPEG", quality=92)
        return target
    if source.startswith("synthetic:solid:"):
        from PIL import Image

        Image.new("RGB", (640, 400), hex_to_rgb(source.split(":")[2])).save(
            target, "JPEG", quality=95
        )
        return target
    if source.startswith("synthetic:gradient:"):
        from PIL import Image

        parts = source.split(":")
        start, end = hex_to_rgb(parts[2]), hex_to_rgb(parts[3])
        image = Image.new("RGB", (640, 400))
        pixels = image.load()
        for x in range(640):
            t = x / 639.0
            colour = tuple(round(start[c] + (end[c] - start[c]) * t) for c in range(3))
            for y in range(400):
                pixels[x, y] = colour
        image.save(target, "JPEG", quality=95)
        return target
    raise ValueError(f"unknown source {source!r}")


def evaluate(truth, scores, labels, threshold, mode, attribute_threshold=None, attribute_kinds=None):
    tp = fp = fn = 0
    per_label = {name: {"tp": 0, "fp": 0, "fn": 0} for name in labels}
    predicted_tags = 0
    hit = 0
    if attribute_threshold is None:
        attribute_threshold = threshold
    attribute_kinds = attribute_kinds or set()
    for item, row in zip(truth, scores):
        truth_labels = set(item["labels"])
        predicted = {
            labels[i]
            for i in range(len(labels))
            if float(row[i])
            >= (attribute_threshold if labels[i] in attribute_kinds_labels(labels, attribute_kinds) else threshold)
        }
        predicted_tags += len(predicted)
        if predicted & truth_labels:
            hit += 1
        for name in labels:
            in_truth = name in truth_labels
            in_pred = name in predicted
            if in_truth and in_pred:
                tp += 1
                per_label[name]["tp"] += 1
            elif in_pred:
                fp += 1
                per_label[name]["fp"] += 1
            elif in_truth:
                fn += 1
                per_label[name]["fn"] += 1

    def prf(t, p, n):
        precision = t / (t + p) if t + p else 0.0
        recall = t / (t + n) if t + n else 0.0
        f1 = 2 * precision * recall / (precision + recall) if precision + recall else 0.0
        return precision, recall, f1

    micro = prf(tp, fp, fn)
    macro_p = macro_r = macro_f = 0.0
    counted = 0
    for stats in per_label.values():
        if stats["tp"] + stats["fp"] + stats["fn"] == 0:
            continue
        p, r, f = prf(stats["tp"], stats["fp"], stats["fn"])
        macro_p += p
        macro_r += r
        macro_f += f
        counted += 1
    if counted:
        macro_p /= counted
        macro_r /= counted
        macro_f /= counted
    return {
        "mode": mode,
        "threshold": threshold,
        "micro_precision": round(micro[0], 4),
        "micro_recall": round(micro[1], 4),
        "micro_f1": round(micro[2], 4),
        "macro_precision": round(macro_p, 4),
        "macro_recall": round(macro_r, 4),
        "macro_f1": round(macro_f, 4),
        "tp": tp,
        "fp": fp,
        "fn": fn,
        "mean_tags_per_image": round(predicted_tags / len(truth), 2) if truth else 0.0,
        "hit_rate": round(hit / len(truth), 4) if truth else 0.0,
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description="CLIP tagger evaluation")
    parser.add_argument("--model-dir", required=True)
    parser.add_argument("--ground-truth", required=True)
    parser.add_argument("--media-dir", required=True)
    parser.add_argument("--out", default=None)
    parser.add_argument("--label", default=None, help="also evaluate only these labels (comma separated)")
    args = parser.parse_args(argv)

    report_dir = os.path.dirname(os.path.abspath(args.ground_truth))
    repo = os.path.abspath(os.path.join(HERE, ".."))
    # The committed ground truth refers to its media dir only through entries;
    # keep the default media dir outside the repo.
    tagger = load_tagger_module()
    labels = tagger.LABEL_NAMES
    label_set = set(labels)
    truth_doc = json.load(open(args.ground_truth, encoding="utf-8"))
    entries = truth_doc["images"]
    for entry in entries:
        unknown = [name for name in entry["labels"] if name not in label_set]
        if unknown:
            print(f"ground truth {entry['id']} has labels outside the tagger set: {unknown}", file=sys.stderr)
            return 2
    os.makedirs(args.media_dir, exist_ok=True)

    usable, skipped, images = [], [], []
    from PIL import Image

    for entry in entries:
        path = materialise(entry, args.media_dir)
        if path is None:
            skipped.append({"id": entry["id"], "source": entry["source"], "reason": "image not available"})
            continue
        usable.append(entry)
        images.append(Image.open(path))
    if not usable:
        print("no ground-truth images are available", file=sys.stderr)
        return 1

    model = tagger.ClipModel(args.model_dir)
    missing = model.missing()
    if missing:
        print(missing, file=sys.stderr)
        return 2
    try:
        probabilities, cosines = model.scores(images)
    except tagger.RuntimeMissing as error:
        print(str(error), file=sys.stderr)
        return 2
    except RuntimeError as error:
        print(str(error), file=sys.stderr)
        return 1

    sweep = [evaluate(usable, probabilities, labels, t, "probability") for t in THRESHOLDS]
    cosine_sweep = [evaluate(usable, cosines, labels, t, "cosine") for t in COSINE_THRESHOLDS]
    attribute_labels = {name for name, kind, _ in tagger.LABELS if kind in ATTRIBUTE_KINDS}
    grouped = grouped_scores(tagger, cosines)
    grouped_sweep = []
    for content_t in GROUPED_CONTENT:
        for attribute_t in GROUPED_ATTRIBUTE:
            row = evaluate(
                usable,
                grouped,
                labels,
                content_t,
                "grouped",
                attribute_threshold=attribute_t,
                attribute_kinds=attribute_labels,
            )
            row["content_threshold"] = content_t
            row["attribute_threshold"] = attribute_t
            grouped_sweep.append(row)
    candidates = sweep + cosine_sweep + grouped_sweep
    best = max(
        candidates,
        key=lambda row: (row["micro_f1"], row["hit_rate"], -row["mean_tags_per_image"]),
    )
    recommended_mode = best["mode"]
    recommended_threshold = best["threshold"]
    recommended_attribute_threshold = best.get("attribute_threshold", best["threshold"])

    def detail(mode, threshold, attribute_threshold=None):
        if mode == "probability":
            rows = probabilities
        elif mode == "cosine":
            rows = cosines
        else:
            rows = grouped
        if attribute_threshold is None:
            attribute_threshold = threshold
        predicted_sets = []
        top1_hits = 0
        per_label = {}
        for item, row, global_row in zip(usable, rows, probabilities):
            predicted = {
                labels[i]
                for i in range(len(labels))
                if float(row[i])
                >= (attribute_threshold if labels[i] in attribute_labels else threshold)
            }
            predicted_sets.append(predicted)
            # Top-1 uses the global softmax, the only score comparable across
            # the content and attribute groups.
            best_label = labels[int(global_row.argmax())]
            if best_label in set(item["labels"]):
                top1_hits += 1
            for name in labels:
                stats = per_label.setdefault(name, {"tp": 0, "fp": 0, "fn": 0})
                in_truth = name in item["labels"]
                in_pred = name in predicted
                if in_truth and in_pred:
                    stats["tp"] += 1
                elif in_pred:
                    stats["fp"] += 1
                elif in_truth:
                    stats["fn"] += 1
        per_label_table = []
        for name, stats in per_label.items():
            if stats["tp"] + stats["fp"] + stats["fn"] == 0:
                continue
            precision = stats["tp"] / (stats["tp"] + stats["fp"]) if stats["tp"] + stats["fp"] else 0.0
            recall = stats["tp"] / (stats["tp"] + stats["fn"]) if stats["tp"] + stats["fn"] else 0.0
            per_label_table.append(
                {
                    "label": name,
                    "tp": stats["tp"],
                    "fp": stats["fp"],
                    "fn": stats["fn"],
                    "precision": round(precision, 3),
                    "recall": round(recall, 3),
                }
            )
        per_label_table.sort(key=lambda row: (-row["tp"], -row["fp"], row["label"]))
        per_image = []
        for item, row, global_row, predicted in zip(usable, rows, probabilities, predicted_sets):
            ranked = sorted(
                ((labels[i], float(row[i])) for i in range(len(labels))),
                key=lambda pair: -pair[1],
            )[:5]
            ranked_global = sorted(
                ((labels[i], float(global_row[i])) for i in range(len(labels))),
                key=lambda pair: -pair[1],
            )[:5]
            per_image.append(
                {
                    "id": item["id"],
                    "truth": item["labels"],
                    "predicted": sorted(predicted),
                    "top5": [{"label": name, "p": round(p, 4)} for name, p in ranked],
                    "top5_global": [
                        {"label": name, "p": round(p, 4)} for name, p in ranked_global
                    ],
                }
            )
        return {
            "mode": mode,
            "threshold": threshold,
            "attribute_threshold": attribute_threshold if mode == "grouped" else None,
            "top1_accuracy": round(top1_hits / len(usable), 4),
            "per_label": per_label_table,
            "per_image": per_image,
        }

    report = {
        "label_set": tagger.LABEL_SET_VERSION,
        "provider": tagger.PROVIDER,
        "labels": len(labels),
        "ground_truth": os.path.basename(args.ground_truth),
        "images_evaluated": len(usable),
        "images_skipped": skipped,
        "sweep": sweep,
        "cosine_sweep": cosine_sweep,
        "grouped_sweep": grouped_sweep,
        "recommended_mode": recommended_mode,
        "recommended_threshold": recommended_threshold,
        "recommended_attribute_threshold": recommended_attribute_threshold,
        "detail": detail(recommended_mode, recommended_threshold, recommended_attribute_threshold),
        "detail_probability_at_default": detail("probability", tagger.DEFAULT_THRESHOLD),
    }
    if args.out:
        os.makedirs(os.path.dirname(os.path.abspath(args.out)), exist_ok=True)
        with open(args.out, "w", encoding="utf-8") as handle:
            json.dump(report, handle, indent=2, ensure_ascii=False)
            handle.write("\n")

    print(f"# CLIP tagger evaluation — label_set {report['label_set']}, {len(labels)} labels, "
          f"{len(usable)} images ({len(skipped)} skipped)")
    print()
    print("| mode | threshold | micro P | micro R | micro F1 | macro F1 | tags/img | hit rate |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for row in sweep + cosine_sweep:
        print(
            f"| {row['mode']} | {row['threshold']:.2f} | {row['micro_precision']:.3f} | "
            f"{row['micro_recall']:.3f} | {row['micro_f1']:.3f} | {row['macro_f1']:.3f} | "
            f"{row['mean_tags_per_image']:.2f} | {row['hit_rate']:.3f} |"
        )
    print()
    print("| grouped content | grouped attribute | micro P | micro R | micro F1 | macro F1 | tags/img | hit rate |")
    print("| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for row in grouped_sweep:
        print(
            f"| {row['content_threshold']:.2f} | {row['attribute_threshold']:.2f} | "
            f"{row['micro_precision']:.3f} | {row['micro_recall']:.3f} | {row['micro_f1']:.3f} | "
            f"{row['macro_f1']:.3f} | {row['mean_tags_per_image']:.2f} | {row['hit_rate']:.3f} |"
        )
    print()
    print(f"recommended: {recommended_mode} content >= {recommended_threshold:.2f}, "
          f"attribute >= {recommended_attribute_threshold:.2f}; "
          f"top1 accuracy {report['detail']['top1_accuracy']:.3f}")
    print()
    print("| label | TP | FP | FN | precision | recall |")
    print("| --- | ---: | ---: | ---: | ---: | ---: |")
    for row in report["detail"]["per_label"]:
        print(f"| {row['label']} | {row['tp']} | {row['fp']} | {row['fn']} | {row['precision']:.2f} | {row['recall']:.2f} |")
    return 0


if __name__ == "__main__":
    sys.exit(main())
