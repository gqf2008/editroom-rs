# Wave 3 E — 平台与真上屏（进行中，配额中断后单会话推进记录）

## 当前状态（2026-12-18 19:15 CST）

- **真上屏截屏**：`scripts/onscreen-capture.sh` 已写（真实窗口、非 `--demo`、非离屏），在**已解锁**会话（`CGSSessionScreenIsLocked` 不存在）中实跑一次（`onscreen-capture-attempt.log`）：
  - 工程由真实媒体经 app CLI 建立并保存成功（`real-media.room`，4 素材）；
  - 01/02 截图得到 **1000×1000 占位图**（macOS Screen Recording 权限未授予该进程时的典型结果），03/04 窗口找不到（`screencapture -l` 报 `could not create image from window`）；
  - 结论：本会话未取得真实 editor 窗口上屏截图；需给终端/运行进程授予「屏幕录制」权限后在解锁会话重跑本脚本。**未验证**。
- **真上屏 present 帧率 / 可听设备时钟音画同步**：未做（同受截屏/上屏验证环境限制；`docs/evidence/p2/e2e/playback.*` 为 `silent:true` 墙钟口径）。
- **Linux（colima 一次性环境）**：WIP 阶段已用 `COLIMA_HOME=/Volumes/DataExt/tmp/colima` 启动并构建镜像（外盘 9.4G，单会话中已 `colima stop`）；容器内 FFmpeg 8.x LGPL 构建、workspace build/test/clippy、Xvfb smoke 均**未跑完**；`scripts/linux-verify.sh` 的 colima 模式待续。
- **Windows**：无真机，仅做交叉检查与 `scripts/package-windows.ps1` 草稿（见 `docs/PLATFORM.md`），**未在 Windows 实机验证**。
- **未完成**：Linux 全量构建/Xvfb smoke、真上屏截图/帧率/可听同步、Windows 实机（需 Owner 提供机器）。
