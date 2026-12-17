# earlier-runs — 之前几轮的输出，用来看运行之间的出入

`../spike-a-run.log` 和 `../spike-b-run.log` 是写进两个 README 的那一轮。这里是同一测量路径在此之前跑出的几轮，
原样保留（`*-stdout.txt` 是 `run_all.sh` 的输出表，`*-full.log` 是它写到 `results/` 的完整报告）。

| 文件 | 说明 |
| --- | --- |
| `spike-a-run1-stdout.txt` | Spike A 第一轮完整矩阵 |
| `spike-a-run2-stdout.txt` | Spike A 第二轮 |
| `spike-a-run3-full.log`、`spike-a-run3-stdout.txt` | Spike A 第三轮，带完整报告。表里 `exit 2` 行的 mode 列显示成 `--mode`，是脚本当时的一个缺陷（取错了参数），之后已修正，数字不受影响 |
| `spike-b-run1-stdout.txt` | Spike B 第一轮 |
| `spike-b-run2-full.log`、`spike-b-run2-stdout.txt` | Spike B 第二轮 |

这几轮和最终那一轮之间改过的只有：脚本的输出格式与退出码处理、看门狗（没有新帧时提前结束）、以及只影响**未锁屏**会话的逻辑
（离屏模式不再请求刷新回调）。测量路径本身没有变；每一轮都是在锁屏状态下跑的。

Spike A 四轮的帧率（fps）与进程 CPU%，四列依次是第一、二、三轮和最终一轮：

```text
h264-1080p30    decode        fps 1014 /  990 / 1006 / 1016     cpu% 737 / 732 / 732 / 736
hevc-1080p30    decode        fps  763 /  754 /  770 /  774     cpu% 631 / 634 / 635 / 636
h264-4kp30      decode        fps  237 /  233 /  236 /  235     cpu% 613 / 619 / 614 / 615
hevc-4kp30      decode        fps  214 /  208 /  209 /  212     cpu% 726 / 729 / 720 / 728
h264-1080p30    offscreen     fps  154 /  151 /  155 /  155     cpu% 528 / 542 / 538 / 533
h264-4kp30      offscreen     fps   56 /   54 /   54 /   55     cpu% 667 / 672 / 669 / 671
hevc-4kp30      offscreen     fps   55 /   54 /   54 /   53     cpu% 786 / 786 / 785 / 784
h264-4kp30      30 fps 网格   fps 29.7 / 29.7 / 29.7 / 29.6     cpu% 343 / 330 / 330 / 332
hevc-4kp30      30 fps 网格   fps 29.8 / 29.6 / 29.6 / 29.6     cpu% 400 / 405 / 405 / 407
synthetic-1080p offscreen     fps  255 /  253 /  253 /  248     cpu%  83 /  83 /  82 /  83
synthetic-4k    offscreen     fps   94 /   93 /   93 /   94     cpu%  85 /  85 /  85 /  85
```

同一档的帧率出入不超过 4%，CPU% 不超过 6%。

Spike B 的 |同步误差| 95 分位，WAV 那一组三轮里是 2.17 / 2.07 / 2.17 ms；三组输入的解码起点偏移三轮一致（0.00 ms 与 −21.38 ms）。
