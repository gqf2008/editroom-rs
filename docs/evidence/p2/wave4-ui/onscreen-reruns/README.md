# issue 12 复跑证据（8 轮，`ONSCREEN_SHOTS=core`）

解锁会话连续 8 次 `ONSCREEN_SHOTS=core scripts/onscreen-capture.sh <run-dir>`（HEAD `5ce8fb4`，评审修复后），
每轮 exit 0、`ONSCREEN-CAPTURE OK: 6 shots`。

每轮 `run-XX/` 保留：

- `capture.log`：该轮完整日志（`SHOT OK` 行含 sha256、bytes、是否 `stable=yes`；首行 `HEAD`/`uncommitted`；
  `uncommitted` 是循环里已被本轮改写的证据文件（PNG/日志）本身，源码 0 改动）；
- `sha256.txt`：该轮 6 张 PNG 的完整 sha256（对应 `01_editor_paused`、`02_playing`、`02b_playing_later`、
  `03_export_panel`、`04_magic_panel`、`05_graded`）；
- 镜头脚本 `*.txt` 与 app 日志 `*.app.log`、`real-media.room`。

PNG 去重（评审 P2-7）：逐字节相同的图只存一份——`01_editor_paused`、`04_magic_panel`、`05_graded` 8 轮相同，
只在 `run-01/` 存 PNG（其余轮以 `sha256.txt` 对应）；`02_playing`、`02b_playing_later`（播放中单抓，按设计不判稳定）
与 `03_export_panel`（面板里显示各 run 目录的默认输出路径 `run-XX/real-media.mp4`，故文字不同）每轮各存。
共 27 张唯一 PNG（16 MB）。

稳定判定口径：静态镜头 4/6 每轮 `stable=yes`（8 轮 32/48）；`02_playing`/`02b_playing_later` 走 `shot_once` 单抓。
