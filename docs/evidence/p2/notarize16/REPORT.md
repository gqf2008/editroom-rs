# macOS DMG 公证与装订（notarize16）

分支 `team/notarize16`，基点 main `0290d3b`。Owner 于 2026-12-22 指示「继续推进」并授权对现有 macOS DMG
调用 Apple `notarytool` 做公证与 staple（仅本产品，不做其它外部操作）。本轮没有 push、合并、打 tag 或对外发布，
没有修改系统设置，没有创建或复用钥匙串 profile，没有删除私有凭据文件。

## 1. 输入产物与安全边界

- 复用 `release-macos15` 的外盘产物（`docs/evidence/p2/release-macos15/REPORT.md`）：
  `/Volumes/DataExt/tmp/cargo-targets/release-macos15-44eef896/dist/Editroom.app` 与
  `Editroom-0.1.0-macos-arm64.dmg`。公证前核对：DMG 25,138,687 B、SHA-256
  `c73c4b10bca3183271871ffaa4bd58d1d38186fe60eb4be4444cae71a5fc210c`，与 REPORT 一致；
  `codesign --verify --deep --strict --verbose=2 Editroom.app` rc 0，`hdiutil verify` rc 0。
- 自建 FFmpeg 前缀 `/Volumes/DataExt/tmp/editroom-ffmpeg-lgpl/macos-arm64` 仍在，本轮没有重建 FFmpeg 或 app。
- 产物复制到本 worktree 自己的外盘 target/dist：
  `/Volumes/DataExt/tmp/cargo-targets/notarize16-fddc15bc/dist/{Editroom.app,Editroom-0.1.0-macos-arm64.dmg}`，
  全部公证、装订与验证都在该目录进行。
- 凭据从本机私有目录的三个文件（Apple ID、Team ID、app-specific password）读入 shell 变量后通过
  `xcrun notarytool submit --apple-id … --team-id … --password …` 传入；未使用 `set -x`，未打印/回显任何凭据，
  未写进仓库、日志、证据或提交信息。notarytool/stapler 输出先落外盘临时目录，入库文件均经脱敏
  （邮箱 → `<APPLE_ID>`，Apple ID / Team ID / 密码 / 签名身份 → `<REDACTED>`）。已扫描
  `docs/evidence/p2/notarize16/`：不含凭据文件内容的任何片段、不含邮箱或签名身份字符串。

## 2. 提交记录（全部 8 次，均为 Accepted）

每次提交的原始 JSON 状态见 [`submissions.json`](submissions.json)。

| # | 目的 | 提交 ID | 状态 |
| --- | --- | --- | --- |
| 1 | 现有未签名 DMG（确认 notarytool 接受 DMG；stapler 对 DMG 与 app 均成功） | `c4e0ff99-cfbd-4b30-87da-9982172a60bf` | Accepted |
| 2 | 用已 staple 的 app 重制、尚未签名的 DMG | `d34d0209-d67a-4812-8419-1f1a267efb8b` | Accepted |
| 3 | 对 #2 的 DMG 加 Developer ID 签名后（`spctl` 对未签名 DMG 判 `rejected / no usable signature`） | `dd4b851e-b0f8-4a12-b428-c8e134a11770` | Accepted |
| 4 | `scripts/notarize-macos.sh` 首次端到端试跑：提交 1 已 Accepted，随后本地重制 DMG 时临时文件命名 bug（见 §4） | `5ae67a1e-a670-463c-a7bb-353f15332b36` | Accepted |
| 5 | 修复文件名 bug 后脚本正式运行，提交 1（原 DMG） | `62a9dc0d-b882-4c28-8393-20277834b06d` | Accepted |
| 6 | 修复文件名 bug 后脚本正式运行，提交 2（含 stapled app 的 DMG） | `79d2176d-20d0-44c3-b523-d49833ae2438` | Accepted |
| 7 | 修复 umask 权限 bug 后脚本运行，提交 1（原 DMG） | `37c8196e-1818-4422-b167-3540d6806a91` | Accepted |
| 8 | 修复 umask 权限 bug 后脚本运行，提交 2（含 stapled app 的最终 DMG） | `3b46418d-82db-47aa-87b1-cf1173f90e66` | Accepted |

最终产物来自 #7/#8 这一轮完整脚本运行；#1–#4 是确认 DMG 上传格式、DMG 签名对 `spctl` 的必要性以及脚本自身排错，
#5/#6 的 DMG 因 §4 的 umask 缺陷（DMG 内 app 权限变为 700/600）被 #7/#8 版本取代，
均未修改 Apple 侧或系统状态。没有出现 Invalid/Rejected 或 403/协议错误，因此没有 `notarytool log` 取件。

## 3. 最终产物与验证（`evidence-final` 与 `final-mount` 证据）

最终 DMG（外盘，不入库二进制）：

```text
/Volumes/DataExt/tmp/cargo-targets/notarize16-fddc15bc/dist/Editroom-0.1.0-macos-arm64.dmg
```

| 项 | 值 |
| --- | --- |
| 大小 | **25,151,708 B** |
| SHA-256 | `4ed63b8523a54d7e46d6747175f44c330fae1320fc94c6035b597afed8e08158`（`DMG-SHA256.txt`） |
| app | `/Volumes/DataExt/tmp/cargo-targets/notarize16-fddc15bc/dist/Editroom.app`（已 staple，`Contents/CodeResources` 为装订票据） |
| 与输入差异 | 输入 25,138,687 B / `c73c4b10…`；最终版本差异来自 app 装订票据、DMG 重建，以及 DMG 的 Developer ID 签名与装订 |
| 权限 | DMG 与 `DMG-SHA256.txt` 644；DMG 内 app 的 `Contents`/`MacOS`/可执行文件 755、普通文件 644、`CodeResources` 644（`app-contents-perms.txt`、`app-macos-perms.txt`、`codesign-copied-app.txt`） |

验证结果均为命令真实退出码（原始输出在脱敏文件里）：

| 检查 | 结果 |
| --- | --- |
| `xcrun notarytool submit … --wait --output-format json` | 两次均 `status=Accepted`、`message=Processing complete`（`notarytool-submit-{1,2}.json`） |
| `xcrun stapler staple <dmg>`（两次）与 `<app>` | rc 0，`The staple and validate action worked!`（`stapler-*.txt`） |
| `xcrun stapler validate <app>` / `<dmg>` | rc 0，`The validate action worked!`（`validate-app.txt`、`validate-dmg.txt`） |
| `codesign --verify --deep --strict --verbose=2 Editroom.app` | rc 0，`valid on disk` / `satisfies its Designated Requirement`（`codesign-app-verify.txt`） |
| `codesign --verify --verbose=2 <dmg>` | rc 0（`codesign-dmg-verify.txt`） |
| `hdiutil verify <dmg>` | rc 0，VALID（`hdiutil-verify.txt`） |
| `spctl -a -vv -t exec Editroom.app` | rc 0：`accepted`，`source=Notarized Developer ID`，`origin=Developer ID Application: <REDACTED>`（`spctl-app.txt`） |
| `spctl -a -t open --context context:primary-signature -v <dmg>` | rc 0：`accepted`，`source=Notarized Developer ID`（`spctl-dmg-open.txt`） |
| `spctl -a -vv <dmg>`（无 `-t open` 语境） | rc 3：`rejected (the code is valid but does not seem to be an app)`（`spctl-dmg-raw.txt`；DMG 不是 app，属预期，DMG 的正确评估命令是上一行） |
| 挂载 | `hdiutil attach -nobrowse -readonly <dmg>` rc 0，挂载点 `/Volumes/Editroom 0.1.0`，内容为 `Applications -> /Applications` 与 `Editroom.app`（`final-dmg-*.txt`）；`hdiutil detach` rc 0。直接挂到 `/Volumes/DataExt/tmp/…` 下曾返回「权限被拒绝」，改用默认挂载点，未改任何系统设置 |
| 从 DMG 拷出 app 复验 | 拷贝到外盘目录后 `stapler validate` rc 0、`spctl -a -vv -t exec` rc 0（`accepted` / `source=Notarized Developer ID`）、`codesign --verify --deep --strict` rc 0（`validate-copied-app.txt`、`spctl-copied-app.txt`、`codesign-copied-app.txt`）；拷贝后 `Contents/MacOS/editroom-app` 755、目录 755 |
| 隔离 `env -i` 导出 | 从 DMG 拷出的 app：`--new --import clip-a.mp4 --append --export out.mp4` rc 0、stdout 0 B、输出 424,162 B；包内 ffprobe rc 0：h264 1280×720 + aac，12.000 s（`clean-export-*`） |

脚本最终验证的汇总 JSON 见 [`summary.json`](summary.json)（7 项 check 全部 0）。

## 4. 工具化：`scripts/notarize-macos.sh`

- `scripts/package-macos.sh` **未改**，默认流程仍只构建/签名/打包，不调用 notarytool、不上传。
- 新增独立脚本 `scripts/notarize-macos.sh`，只有显式调用才会上传；支持：
  `--dmg`、`--app`、`--identity`（或 `CODESIGN_IDENTITY`）、凭据三文件 `--apple-id-file/--team-id-file/--password-file`
  （或 `NOTARY_APPLE_ID_FILE`/`NOTARY_TEAM_ID_FILE`/`NOTARY_PASSWORD_FILE`）、可选 `--keychain-profile`
  （或 `NOTARY_KEYCHAIN_PROFILE`，不创建钥匙串项）、`--output-dir`、`--volume-name`、`--timeout`；
  `--preflight` 只做本地 `codesign`/`hdiutil` 检查（无需凭据、不联网）；`--selftest` 校验参数缺值/空值/未知参数
  与脱敏（无需上传）。
- 流程：本地预检 app 签名与 DMG → 用 `--identity` 给 DMG 签名 → 提交 1 → 不合规则失败并取脱敏 `notarytool log`
  退出非 0 → Accepted 后 staple DMG 与 app → 用 staple 过的 app（`Applications` 符号链接、原卷名）重建 DMG →
  签名 → 提交 2 → staple 最终 DMG → 校验 stapler validate、spctl（app 与 DMG 的 `-t open` 语境）、codesign、
  hdiutil，写 `summary.json` 与 `DMG-SHA256.txt`。提交 1 失败时在 staple 之前即退出（不会产生已 staple 的产物）；
  提交 1 成功之后的 staple/重建/提交 2 任一步失败时保留第一份已 staple 的 DMG，提交 2 被拒时候选留在 `.new.dmg`。
  凭据只读入 shell 变量并写入权限 600 的临时文件（输出目录下 `.raw`，退出时 trap 清除），不打印；但传入 notarytool 的
  `--apple-id/--team-id/--password` 是命令行参数，运行期间同一用户可通过 `ps` 看到（见 §5 残留风险；脚本另支持
  可选的 `--keychain-profile` 路线）。所有写入 `--output-dir` 的日志都经过脱敏函数。脚本不打印凭据或签名身份，
  失败退出非 0。
- 首次试跑暴露并修复的 bug（1）：重建 DMG 的临时路径曾写成 `<name>.dmg.new`，`hdiutil create` 实际产出
  `<name>.dmg.new.dmg`，后续 `codesign` 找不到文件退出 1（提交 #4 已 Accepted 但流程失败）。改为
  `<name>.new.dmg` 后整流程 rc 0（提交 #5/#6）。
- 第二次自查发现并修复的 bug（2）：脚本开头 `umask 077` 也作用到 `cp -R` 重建的 app 与新建 DMG，使
  DMG 内目录/可执行文件变成 `700`、`CodeResources` 成为 `600`（并在 `dist` 的 app 装订票据上留下 600）。
  改为全局 `umask 022`，只对 `$output_dir/.raw` 设 `chmod 700`、对 `.raw/secrets` 设 `chmod 600`；
  把 `dist/Editroom.app/Contents/CodeResources` 调回 644（模式不影响 `codesign`，重新校验 rc 0）后重跑脚本
  （提交 #7/#8），重制 DMG 内 app 权限恢复 755/644，`codesign`/`stapler validate`/`spctl` 与隔离导出全部通过。
- 本地校验：`bash -n scripts/notarize-macos.sh` rc 0、`shellcheck -S warning scripts/notarize-macos.sh` rc 0、
  `scripts/notarize-macos.sh --selftest` rc 0（`option and redaction selftest OK`）、对最终产物 `--preflight` rc 0。

## 5. 未验证项与剩余风险

- **没有在第二台干净的 Mac 上做浏览器下载（带 quarantine）→ 双击 → 断网首次启动的实体验证**；本地 `spctl`
  已判 `accepted / Notarized Developer ID`，app 与 DMG 均有 stapled ticket（`stapler validate` 本地通过），但真实
  另一台机器上的 Finder/Gatekeeper 交互未执行。未验证 macOS 13 真机与 x86_64（仍只有 arm64 包）。
- 最终 app 未重新做真窗口 GUI 验证；本轮只对最终产物做了 fresh 拷贝后的 `env -i` headless 导出与签名/Gatekeeper
  校验。app 可执行代码未变（装订仅新增票据文件），`codesign --deep --strict` 通过；真窗口解码绘制见
  `docs/evidence/p2/release-macos15/REPORT.md`。
- `notarytool history` 未运行（没有现成 profile，按授权未创建/复用其它项目的 profile）。
- **凭据 argv 暴露（残留风险）**：notarytool 没有从环境变量或文件读取 app-specific password 的选项，当前调用把
  `--apple-id/--team-id/--password` 作为命令行参数传入，运行期间同一用户可经 `ps` 看到；输出、日志与证据均不含凭据，
  仅进程表临时可见。脚本支持可选的 `--keychain-profile`（不创建钥匙串项）作为非 argv 路线，本轮未创建/复用 profile。
- 公证与票据绑定本次 app 的 CDHash 与本次 DMG 字节；任何重新构建或修改都需要重新执行公证/装订。
- 未验证 Apple 服务侧吊销/离线首次启动的长期行为；OpenH264/FFmpeg 等许可与源码提供事项同 `release-macos15`
  REPORT，不在本轮范围。
