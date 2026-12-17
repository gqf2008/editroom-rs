# earlier-runs — 之前几轮的输出，用来看运行之间的出入

`../spike-a-run.log` 和 `../spike-b-run.log` 是写进两个 README 的那一轮：评审修复之后、代码定稿时跑的。
这里是同一测量路径在此之前跑出的几轮，原样保留（`*-stdout.txt` 是 `run_all.sh` 的输出表，`*-full.log` 是它写到 `results/` 的完整报告）。

| 文件 | 说明 |
| --- | --- |
| `spike-a-run1-stdout.txt`、`spike-a-run2-stdout.txt` | Spike A 第一、二轮，只有输出表 |
| `spike-a-run3-full.log`、`spike-a-run3-stdout.txt` | Spike A 第三轮，带完整报告。表里 `exit 2` 行的 mode 列显示成 `--mode`，是脚本当时的一个缺陷（取错了参数），之后已修正，数字不受影响 |
| `spike-a-run4-full.log`、`spike-a-run4-stdout.txt` | Spike A 第四轮。**四位评审读的就是这一轮**（评审时它是 `docs/evidence/spike-a-run.log`），`docs/REVIEW-P0.md` 里引用的日志行号对应这个文件 |
| `spike-a-run5-full.log`、`spike-a-run5-stdout.txt` | Spike A 第五轮：评审之后的第一轮重测，模拟播放已经是新的测法；它和最终一轮之间还改了一处解码收尾（见下） |
| `spike-b-run1-stdout.txt` | Spike B 第一轮 |
| `spike-b-run2-full.log`、`spike-b-run2-stdout.txt` | Spike B 第二轮 |
| `spike-b-run3-full.log`、`spike-b-run3-stdout.txt` | Spike B 第三轮。**四位评审读的就是这一轮**（评审时它是 `docs/evidence/spike-b-run.log`） |
| `spike-b-run4-full.log`、`spike-b-run4-stdout.txt` | Spike B 第四轮：评审之后的第一轮重测 |

所有轮次都是在**锁屏**状态下跑的（会话自 2026-12-17 19:05:28 起锁屏），所以都没有上屏的行。

## 轮次之间改了什么

- **第一轮到第四轮**（评审对象）：只改了脚本的输出格式与退出码处理、看门狗（没有新帧时提前结束），以及只影响**未锁屏**会话的逻辑
  （离屏模式不再请求刷新回调）。测量路径没有变。
- **第四轮到最终一轮**（评审之后，见 `docs/REVIEW-P0.md`）：
  1. `decode` 模式不计预热（之前 14 秒全程计入）；
  2. 「30 fps 定时网格」换成了「模拟播放」：旧测法每一拍出一帧、解码线程不受节制地往前解，CPU% 被过度解码抬高；
     新测法每一拍按时间戳选帧、解码线程被有界队列节流，CPU% 才是播放的代价。两者的数字不能互相比较；
  3. 新增两支 4K60 片源和对应的行；
  4. 进程 CPU% 统一取测量窗口，解码线程的 CPU% 单独一行；
  5. 第五轮之后：最后一个包发完后，解码器里滞留的几帧也走转换和显示（之前只计数、不转换）。
- Spike B 的五轮测量路径相同；评审之后的改动（回调里不再分配内存、`Pcm::at` 不再可能 panic、时钟外推去掉 u32 截断、
  交叉相关的负偏移分支不再溢出）都不改变正常路径上的数字。

## Spike A

### 不限速的离屏模式（六轮口径相同）

六列依次是第一到第五轮和最终一轮。

```text
h264-1080p30     offscreen   -      fps 153.5 / 150.5 / 155.2 / 154.9 / 152.2 / 159.2
hevc-1080p30     offscreen   -      fps 150.5 / 145.3 / 149.2 / 148.9 / 148.2 / 154.1
h264-4kp30       offscreen   -      fps 56.2 / 54.2 / 55.5 / 55.2 / 55.2 / 56.5
hevc-4kp30       offscreen   -      fps 54.5 / 53.6 / 53.7 / 53.3 / 56.4 / 56.1
synthetic-1080p  offscreen   -      fps 254.5 / 252.5 / 252.2 / 247.5 / 253.4 / 252.7
synthetic-4k     offscreen   -      fps 94.2 / 92.9 / 94.2 / 94.1 / 94.6 / 94.8
h264-1080p30     offscreen   -      cpu% 528 / 542 / 538 / 533 / 546 / 525
hevc-1080p30     offscreen   -      cpu% 643 / 642 / 639 / 637 / 645 / 627
h264-4kp30       offscreen   -      cpu% 667 / 672 / 669 / 671 / 657 / 657
hevc-4kp30       offscreen   -      cpu% 786 / 786 / 785 / 784 / 785 / 762
synthetic-1080p  offscreen   -      cpu% 83 / 83 / 82 / 83 / 82 / 82
synthetic-4k     offscreen   -      cpu% 85 / 85 / 85 / 85 / 85 / 85
```

同一档的帧率在六轮之间的出入不超过 5.7%，CPU% 不超过 4.0%（都相对最终一轮，取各档里最大的一个）。

### 模拟播放（60 Hz 网格）

口径相同的只有第五轮和最终一轮，两列依次是它们。

```text
h264-1080p30     offscreen   60Hz   fps 30.0 / 30.0
hevc-1080p30     offscreen   60Hz   fps 30.0 / 30.0
h264-4kp30       offscreen   60Hz   fps 30.0 / 30.0
hevc-4kp30       offscreen   60Hz   fps 30.0 / 30.0
h264-4kp60       offscreen   60Hz   fps 60.0 / 60.0
hevc-4kp60       offscreen   60Hz   fps 60.0 / 60.0
h264-1080p30     offscreen   60Hz   cpu% 36 / 36
hevc-1080p30     offscreen   60Hz   cpu% 37 / 37
h264-4kp30       offscreen   60Hz   cpu% 77 / 76
hevc-4kp30       offscreen   60Hz   cpu% 86 / 85
h264-4kp60       offscreen   60Hz   cpu% 144 / 143
hevc-4kp60       offscreen   60Hz   cpu% 165 / 163
```

### 只解码（不计预热）

口径相同的只有第五轮和最终一轮；第五轮里解码器滞留的帧还没有经过颜色转换。

```text
h264-1080p30     decode      -      fps 985.0 / 985.2
hevc-1080p30     decode      -      fps 760.4 / 772.0
h264-4kp30       decode      -      fps 237.0 / 234.9
hevc-4kp30       decode      -      fps 214.8 / 215.5
h264-4kp60       decode      -      fps 236.6 / 235.0
hevc-4kp60       decode      -      fps 224.3 / 224.7
h264-1080p30     decode      -      cpu% 737 / 721
hevc-1080p30     decode      -      cpu% 633 / 629
h264-4kp30       decode      -      cpu% 619 / 604
hevc-4kp30       decode      -      cpu% 722 / 712
h264-4kp60       decode      -      cpu% 585 / 578
hevc-4kp60       decode      -      cpu% 705 / 706
```

### 旧的「30 fps 定时网格」测法

只在第一到第四轮里有。解码不受节制，CPU% 偏高，**不能和上面的模拟播放比**。

```text
h264-4kp30       offscreen   30fps  fps 29.6 / 29.7 / 29.6 / 29.6   第一至第四轮
hevc-4kp30       offscreen   30fps  fps 29.8 / 29.6 / 29.6 / 29.6   第一至第四轮
h264-4kp30       offscreen   30fps  cpu% 325 / 343 / 330 / 332   第一至第四轮
hevc-4kp30       offscreen   30fps  cpu% 400 / 413 / 405 / 407   第一至第四轮
```

评审 D 用这一版代码复跑（3 秒短窗口）量到 HEVC 4K 的 CPU 是 373%，比第四轮的 407% 低 8.4%，
超出了当时文档声明的「不超过 6%」。评审 D 以为原因是自己复跑时会话已解锁，但那是读错了节点（它查的是 `ioreg -n IOHIDSystem`，
那里没有这个键），会话其实一直锁着——所以这是**同一会话状态下**的出入，原先的容差声明偏窄。
加上评审 D 的这一次，HEVC 4K 这一档的 CPU% 在 373–413% 之间。

## Spike B

五列依次是第一到第四轮和最终一轮，每组各量 60 秒。

```text
beeps-wav    |e| p95        2.17 / 2.07 / 2.17 / 2.13 / 1.97
beeps-m4a    |e| p95        2.07 / 2.23 / 2.24 / 2.18 / 2.15
beeps-adts   |e| p95        2.05 / 1.98 / 2.09 / 2.00 / 2.01
beeps-wav    mean           −0.23 / −0.22 / −0.22 / −0.22 / −0.22
beeps-m4a    mean           −0.22 / −0.22 / −0.22 / −0.22 / −0.22
beeps-adts   mean           −0.21 / −0.22 / −0.21 / −0.22 / −0.23
beeps-wav    |e| max        11.99 / 16.55 / 10.43 / 16.21 / 13.75
beeps-m4a    |e| max        5.16 / 4.05 / 3.98 / 3.96 / 4.25
beeps-adts   |e| max        3.87 / 4.14 / 4.37 / 3.90 / 4.09
```

依次是 |误差| 的 95 分位、带符号的均值、|误差| 的最大值（毫秒）。最大值每轮都由定时器的一次迟到决定，所以出入大；
95 分位和均值稳定。解码起点偏移五轮一致：MP4 是 0.00 ms，ADTS 是 −21.38 ms。
