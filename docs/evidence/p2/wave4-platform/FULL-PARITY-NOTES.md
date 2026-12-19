> Leader 注（合并 `00f1692`）：本文写于 `38a3a87`/run2；评审修复后最终 HEAD `faf8d16` 重跑 run4 为 **1034 passed / 0 failed**（8 门禁全 0），tar 74,607,580 B；以 `REPORT.md` §11 与 `linux-colima.log` 为准。

# Wave 4 路线 P — 给 Leader 的回填建议（未改 issues README / FULL-PARITY）

## issue 4（Windows 与 Linux 机器上跑通门禁与 Spike A，含 Linux 的 x11/wayland 特性）

- **Linux 半边**：`scripts/gates.sh` 等价物在 colima 容器里 **8 门禁全 0**（1009 passed / 0 failed，HEAD `38a3a87`），
  smoke 走 X server 抓图（Xvfb 下窗口出现 + `YMAX=235`）；`x11` 特性已在 Linux 走通（Xvfb 与 headless cage），
  `wayland` 特性在 headless cage 下开窗并截图非空白（1280×720）。**仍未验证**：真实 Wayland 桌面/输入事件、headless
  weston（GPUI 需要 `wl_seat`，weston headless 没有）。
- **Windows 半边**：仍**没有机器**；本次做了静态修复（sysinfo 进程 CPU 时钟、`locate_ffmpeg`/`ffprobe_path` 的
  `.exe`/PATH、`$HOME`→`%USERPROFILE%`/`%LOCALAPPDATA%`、非 Unix 进程树 `taskkill /T /F`、`package-windows.ps1`
  拷 CLI）+ 宿主机 `cargo check --target x86_64-pc-windows-gnu`（不依赖 ffmpeg 的 crate + 临时交叉检查 workspace
  覆盖改动文件与整个 editroom-analysis）。**所有 Windows 结论均未经 Windows 实机验证**。
- 建议状态：Linux 半边可视为完成（附 Wayland 限制）；issue 4 整体保持待办（Windows 实机）。

## issue 11（Linux 平台收尾）

| 子项 | 状态（2026-12-19/20，`team/platform-parity4`） |
| --- | --- |
| `scripts/smoke.sh` 在 Linux 失败（GPUI 0.3.0 无 `render_to_image`） | **已解决**：Linux 分支从 X server 取证（`scripts/lib/x11-capture.sh`），无 `DISPLAY` 自 `exec xvfb-run`；macOS 路径不变。容器内 `SMOKE OK ... YMAX=235 YAVG=60.0876` |
| 合并后完整 8 门禁 Linux 重跑 | **全 0**（HEAD `38a3a87`，`linux-colima.log`，1009 passed / 0 failed；run1 的唯一红灯是 virtiofs 大小写折叠卷上的 `paths_equal_is_case_sensitive_on_linux`，测试改为探测卷属性后跳过，ext4 上仍 1 passed） |
| `package-linux.sh`/AppImage | **tar.gz + AppDir 跑通并校验**（74,565,945 B，LGPL ffmpeg CLI 捆绑，ldd 无缺失，AppRun 无头导出 exit 0，Xvfb 窗口 `YMAX=224`）；**AppImage 未产出**（容器无 `appimagetool`） |
| Wayland | headless **cage** + grim 截图非空白（1280×720，`YMAX=235`）；headless **weston 13** panic（无 `wl_seat`；backend 名是 `headless` 不是 `headless-backend`） |
| Xvfb 下 E2E | `e2e-p2.sh` **rc 0**（89 步、8 截图、导出 1,660,346 B）；`e2e-wave3.sh` 容器无声卡在第 37 步 `audio_scrub.device` 失败（app 侧 `editor.rs` 关开关只在打开过流时重置；诊断跑改两行断言后 206/206 步通过） |
| Windows 静态修复 | sysinfo `GetProcessTimes`、`locate_ffmpeg`/`ffprobe_path` `.exe`+PATH、home/APPDATA 路径（新 `editroom-magic::history::home_dir`，API 快照 +1 行）、`tags.rs` `taskkill /T /F`、`package-windows.ps1` 拷 `ffmpeg.exe`/`ffprobe.exe` + GPL 守卫；`#![cfg(unix)]` 整文件测试逐个评估（analysis 4 个都靠 `#!/bin/sh` 假 CLI，暂不能放开） |
| Windows 实机验证 | **仍未做**（没有机器）；`package-windows.ps1` 从未执行 |

建议：issue 11 的 Linux 部分可标记完成（附 AppImage 未产出、开放给 Leader/Owner 的 OpenH264 捆绑/许可口径）；
Windows 部分保持待办（需要机器）。

## 给其他路的建议（都未改，仅记录）

1. **U 路**：`crates/editroom-app/src/content.rs::script_key`（`handle_key_core` 之前）在非 macOS 把
   `Keystroke` 的 `platform` 修饰键映射成 `control`（或 `command_for_keystroke` 对脚本路径同样做），这样脚本里的
   `key cmd-k` 在 Linux 上也匹配；本次是在 e2e 的 Linux 翻译里把 `cmd` 改成 `ctrl` 绕过。
2. **音频/U 路**：`crates/editroom-app/src/backend/editor.rs:820` 的「开关关掉就关闭流并置 `scrub_status="off"`」
   只在 `scrub.is_some()` 时执行；设备打开失败（`scrub_unavailable` 已置位）后关开关不会把
   `device`/`status` 重置回 `not_opened`/`off`。无条件重置（并清 `scrub_unavailable`）后无声卡容器的 e2e-wave3
   原脚本即可通过。
3. **R 路**：`crates/editroom-render/src/source_color.rs:314`、`alpha.rs:61` 各自的私有 `ffprobe_path` 直接
   `join("ffprobe")`，Windows 上找不到 `ffprobe.exe`；建议同 `editroom-export` 的 `ffprobe_sibling` 规则或复用。
4. **Leader/Owner**：
   - `editroom-settings/src/path.rs` 的平台目录解析仍是私有；建议改 `pub`（或抽 `paths` 小模块）供
     `editroom-magic::history` / `editroom-mcp` / `editroom-app` 共用，消除 3 行级重复。
   - Linux 打包的 LGPL CLI 依赖系统 `libopenh264.so.7`（OpenH264 是 BSD 许可但涉及专利/二进制分发口径）；
     发布包是否自带 OpenH264、以及 AppImage 是否需要产出（要不要允许下载 `appimagetool`），需要 Leader/Owner 定。
   - `package-windows.ps1` 需要一台 Windows 机器（或 Windows CI）才能验证。
