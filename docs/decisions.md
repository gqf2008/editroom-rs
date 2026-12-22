# 决策记录（editroom-rs）

> 重大决策留痕：背景、选项、结论、理由。按时间倒序。Owner 的硬约束优先于这里的任何一条。

## D-023 · 2026-12-22 · 发布 v0.1.0（tag `v0.1.0` 推至本机 walgit `origin`）

- **背景**：三平台自包含打包、macOS 公证/装订、发布文档与第三方声明、Linux AppImage 与许可全文均已交付并通过独立评审；Owner 于 2026-12-22 明确指示「打 tag 发版」。
- **结论**：按 `docs/RELEASE.md` 在干净 `main` 上重跑 10 项门禁并保存证据后，创建 annotated tag `v0.1.0` 并推送到 `origin`（仅本机 walgit 8081 实例）；发布说明为 `CHANGELOG.md` 0.1.0 节与 `docs/RELEASE.md`。
- **产物（外盘 `dist/`，不入库）**：macOS DMG 25,151,708 B sha256 `4ed63b8523a54d7e46d6747175f44c330fae1320fc94c6035b597afed8e08158`（已签名/公证/装订）；Linux AppImage 34,775,424 B sha256 `c7d9ce0cfa7d8003a73e656afcfc6f19810536fbdec1d45ad24898c14a1fa0ee`、tar.gz 34,293,163 B sha256 `a6f10bd0e524614c0c66b42d3e6b3afd9bb9041051440933bc16f2be6b97acac`；Windows 无已验证产物（脚本/清单为未实机草稿）。
- **追加（2026-12-23）**：Owner 明确指示「推 GitHub 发 release」后，创建公开仓库 `gqf2008/editroom-rs`，推送 `main` 与 tag `v0.1.0`，并发布 GitHub Release <https://github.com/gqf2008/editroom-rs/releases/tag/v0.1.0>（附件：macOS DMG、Linux AppImage、Linux tar.gz；Windows 无已验证产物）；其它托管/应用商店未发布。
- **边界**：上述 GitHub 公开仓库/Release 之外未推送其它托管或应用商店；未宣称未验证项已通过（无 Homebrew 实体 Mac/x86_64/旧 macOS/quarantine 断网双击；Linux FUSE 直接运行/实体机/x86_64/Wayland；Windows 实机；OpenH264 专利与最终法务审核），均保留在 `docs/PLATFORM.md` §4、`docs/RELEASE.md` §6 与 issue 47。

## D-022 · 2026-12-22 · macOS 公证/装订由独立脚本完成，默认打包不上传

- **背景**：`release-macos15` 只做了 Developer ID hardened runtime 签名，`spctl` 判 `Unnotarized Developer ID`；
  从网络下载的 DMG 要在 Gatekeeper 下无阻碍打开并在离线时首次启动，需要 Apple 公证与 stapling。
- **选项**：(a) 只把命令写进文档，每次手工执行；(b) 新增独立 `scripts/notarize-macos.sh`，显式调用才上传，
  `package-macos.sh` 默认流程不变；(c) 把公证塞进 `package-macos.sh` 的默认流程。
- **结论**：(b)。`scripts/notarize-macos.sh` 接收 `--dmg/--app/--identity`，凭据从 `--apple-id-file/--team-id-file/--password-file`
  （或 `NOTARY_*_FILE` 环境变量）或 `--keychain-profile` 读取，绝不打印；写入输出目录的所有日志脱敏
  （邮箱 → `<APPLE_ID>`，Apple ID/Team ID/密码/签名身份 → `<REDACTED>`）；失败退出非 0。流程为：用 `--identity`
  给 DMG 签名（未签名 DMG 会被 `spctl` 判 `rejected / no usable signature`）→ 提交 1 → Accepted 后 staple DMG 与 app →
  用 stapled app 重建并签名 DMG → 提交 2 → staple 最终 DMG → 校验 `stapler validate`、`spctl`（app 与 DMG 的 `-t open`
  语境）、`codesign`、`hdiutil`。`--preflight` 只做本地检查，`--selftest` 测参数与脱敏，均不上传。
  不创建或复用钥匙串 profile，不改系统设置；凭据文件不入库、不删除。
- **理由**：默认构建路径保持零外部提交，公证只在 Owner 授权的发布动作里显式发生；两次提交覆盖「DMG 内 app 也要
  staple、stapled app 重制 DMG 后需重新公证 DMG」的正规流程；日志脱敏与占位符避免个人信息进入仓库。
- **结果（2026-12-22，`team/notarize16`）**：脚本端到端 rc 0，两次提交均 Accepted
  （`37c8196e-1818-4422-b167-3540d6806a91`、`3b46418d-82db-47aa-87b1-cf1173f90e66`）；最终 DMG 25,151,708 B，
  SHA-256 `4ed63b8523a54d7e46d6747175f44c330fae1320fc94c6035b597afed8e08158`；app 与 DMG 均 `source=Notarized Developer ID`。
  证据 `docs/evidence/p2/notarize16/`。
- **权限**：脚本全局 `umask 022`，只对临时 raw 目录（700）与 secrets 文件（600）收紧；DMG 内 app 为 755/644。
- **残留风险（argv 暴露）**：当前调用把 `--apple-id/--team-id/--password` 作为 notarytool 的命令行参数，运行期间同一用户
  可通过 `ps` 看到；notarytool 没有从环境变量或文件读取密码的选项，只能走 keychain profile 或交互提示。脚本支持可选的
  `--keychain-profile`（/`NOTARY_KEYCHAIN_PROFILE`）作为非 argv 路线，不创建钥匙串项；本轮未创建/复用其它项目 profile。
- **边界**：公证票据绑定本次构建/DMG 字节，重建后需重跑；未在第二台干净 Mac 上做带 quarantine 的断网双击实测，
  未验证 macOS 13 真机或 x86_64；对外发布/打 tag 仍需 Owner 逐次确认。

## D-021 · 2026-12-22 · macOS 发布包捆绑自建 LGPL FFmpeg 与 CLI，不依赖 Homebrew

- **背景**：旧 `scripts/package-macos.sh` 只把本机可执行文件装进 `.app`：`otool -L` 仍指向
  `/opt/homebrew/opt/ffmpeg/lib/libav*`，该 Homebrew FFmpeg 的配置含 `--enable-gpl`、libx264/libx265/libvmaf；
  DMG 既不能在无 Homebrew 的机器上独立运行，也不能作为符合 `ARCHITECTURE.md` §8 约束的发布包。
- **选项**：(a) 继续要求用户安装 Homebrew FFmpeg；(b) 从固定版本官方源码自建 LGPL-only 共享库和
  ffmpeg/ffprobe，把非系统依赖闭包收进 app，改成 `@rpath` 并逐层签名；(c) 静态链接 FFmpeg。
- **结论**：(b)。新增 `scripts/build-ffmpeg-lgpl.sh` 固定 FFmpeg 8.1.4 与 OpenH264 2.7.0 的源码 URL 和
  SHA-256；configure 禁用 GPL/nonfree/version3、静态库、文档、debug 与全部第三方自动探测，只显式启用
  BSD 许可的 OpenH264 以及 Apple VideoToolbox/AudioToolbox。`scripts/package-macos.sh` 必须接收该前缀，
  把库和 CLI 分别装进 `Contents/Frameworks` 与 `Contents/MacOS`，递归拒绝其它绝对外部依赖，
  附 LGPL/OpenH264 许可和对应源码获取说明；Developer ID 签名按 dylib → CLI → app 顺序执行，
  失败时整个包一致回退 ad-hoc，不自动调用 notarytool、staple、推送或发布。
- **理由**：动态库 `@rpath` 自包含同时满足用户双击即用和 LGPL 可替换性；`--disable-autodetect` 比逐个
  猜测 Homebrew 库更能防止构建机环境污染产物。OpenH264 提供无 VideoToolbox 时的 H.264 软件兜底，
  HEVC 仍依赖 VideoToolbox。源码归档摘要、构建配置和 `otool` 证据可复跑审计。
- **修订（评审 P1/P2，同日）**：FFmpeg/OpenH264/主程序统一显式部署目标 **macOS 13.0**
  （`MACOSX_DEPLOYMENT_TARGET`、`-mmacosx-version-min=13.0`；Rust 主程序也加链接参数），构建与打包两端逐个
  Mach-O 校验 minos 等于 Info.plist 的 `LSMinimumSystemVersion`，不再出现声明 13.0 而库实际要 26.5 的失配。
  包内必须同时有仓库 MIT `LICENSE`、AppIcon `LICENSE-Editroom.txt`、FFmpeg LGPL 文本与 OpenH264 BSD 许可；
  缺文件在签名前失败。CLI 参数缺值/空值直接返回用法与 exit 2，并有 `--selftest`。
- **边界**：本机 Developer ID 签名不是公证；隔离环境测试也不是一台从未安装 Homebrew 的实体 Mac。
  公证、stapling 和对外发布仍由 Owner 逐次授权。Linux/Windows 打包不由此决策改变。

## D-020 · 2026-12-22 · macOS 外部终止用运行时 `applicationShouldTerminate:` 钩子接入未保存面板（issue 26）

- **背景**：应用内的红按钮、⌘Q、Quit 菜单与未保存面板已走 `plan_exit` / `UnsavedFlow` / `perform_exit`（issue 24/27），
  但 GPUI 0.3.0 的 macOS 平台 delegate（`GPUIApplicationDelegate`，`gpui_platform_macos-0.3.0/src/platform.rs:60-161`
  用 `ClassBuilder` 注册，`:556` `setDelegate:`）实现了 `applicationWillFinishLaunching:` / `applicationDidFinishLaunching:` /
  `applicationShouldHandleReopen:hasVisibleWindows:` / `applicationWillTerminate:` / `applicationDockMenu:` /
  `application:openURLs:` 与菜单 selector，**没有实现 `applicationShouldTerminate:`**：AppKit 按默认直接终止进程，
  Dock Quit、注销/关机、别的进程调 `NSRunningApplication.terminate()` 或 `NSApp terminate:` 都绕过未保存面板。
- **选项**：
  (a) 不做，记录上游限制（维持 issue 26 原状）；
  (b) 在 `editroom-platform`（允许 unsafe 的平台小 crate）用 Objective-C runtime 给 `NSApp.delegate` 的**实际类**
  （`object_getClass` → 如 `GPUIApplicationDelegate`）运行时 `class_addMethod` 补 `applicationShouldTerminate:`，
  delegate 对象、ivar 与其它方法都不动，app 注册一个主线程 handler 决定 Allow/Defer/Cancel；
  (c) 用 proxy delegate 替换 `NSApp.delegate`，用 `forwardingTargetForSelector:` 转发其它 delegate 消息；
  (d) fork / 私有 patch GPUI。
- **结论**：(b)。
- **理由**：
  - (b) 只补缺失的 selector，保留 GPUI delegate 的身份、ivar 与全部既有 delegate 行为（Dock menu、openURLs、reopen、菜单）；
    安装幂等（只装一次，重复安装返回 `AlreadyInstalled`），delegate 类已实现该 selector 时（上游修复或其它钩子）
    原样返回 `UpstreamPresent` 不覆盖，拿不到 delegate 时返回 `Unavailable` 并记 stderr 警告，不影响启动。
  - (c) 要自行保证 `respondsToSelector:`、`forwardingTargetForSelector:` 和所有 delegate 消息（含 AppKit 新方法）的转发正确，
    还要替换 GPUI 依赖的 delegate 身份；风险大于收益。
  - (d) 违反「不 fork/私有 patch GPUI」的约束；(a) 留着用户可感知的数据丢失路径。
  - 类型编码：`NSApplicationTerminateReply` 是 `NSUInteger`，64 位 `Q`；方法编码 `Q@:@`（真窗口已验证被 AppKit 调用）。
- **与退出流程的对接**：
  - 启动时 `main.rs` 以 `App::to_async()` 注册 handler 并安装钩子；`applicationShouldTerminate:` 回调里：
    状态机有一发性的「自家已批准退出」标志（`quit_app` → `cx.quit()` → `NSApp terminate:` 时直接 `NSTerminateNow`，
    不再问第二次）；有 `NSTerminateLater` 待回复时再来的请求返回 `NSTerminateCancel`（不覆盖待回复状态、不重入）；
    没有 handler 或非 macOS 时 `NSTerminateNow`。
  - 无脏标签：handler 返回 `Allow` → `NSTerminateNow`，即时退出；返回前调用 `print_stats_and_shutdown`
    （打印 `--stats`、关 backend，与 `quit_app` 一致；随后 GPUI `applicationWillTerminate` 的 `shutdown_backend` 幂等，stats 只打一次）。
  - 有脏标签：handler 调 `Workspace::begin_external_termination` → 复用 `request_exit_core(PendingAction::QuitApp)`
    （`plan_exit` 跨全部标签选标签；替换已打开的提示，因为退出是最后一次请求）→ 返回 `Defer` → `NSTerminateLater`，
    同一 Save / Discard / Cancel 面板显示，进程保持。
  - 面板 Cancel / Escape / 提示被其它请求替换 / 标签切换 / Save As 取消等导致流程被丢弃：回答
    `replyToApplicationShouldTerminate:NO`（`cancel_unsaved_confirmation` + `render` 里的 `reconcile_external_termination`
    安全网：AppKit 只欠一次 reply，绝不悬挂 `NSTerminateLater`）；Save（多标签逐个问完）或 Discard 批准退出后：
    `quit_after_external_termination` 打 `--stats`、关 backend，再用 `cx.spawn` 在下一拍前台任务里回
    `replyToApplicationShouldTerminate:YES`（不在 GPUI update 内触发 AppKit 的 `applicationWillTerminate:`，
    也不调用 `cx.quit()`，避免二次询问/递归）。
  - handler 抛 panic 时被 `catch_unwind` 兜住 → 返回 `Cancel`（不放行也不欠 reply）。
- **风险**：依赖 GPUI 固定版本 0.3.0 的 delegate 形态（类名不硬编码，但依赖 `NSApp.delegate` 在 `Application::run`
  启动闭包前已 `setDelegate:`）；升级 GPUI 必须复核——若上游实现了 `applicationShouldTerminate:`，钩子返回
  `UpstreamPresent` 并让位；若 delegate 时序变化，安装返回 `Unavailable` 并记警告，退化为 issue 26 的原状。
  编码 `Q@:@` 只适用于 64 位 macOS（本仓 macOS 目标均为 arm64/x86_64）。钩子只在主线程安装/调用/回复。
  `request_external_termination` 在第一个脏 `Workspace` 返回 `Defer` 即停：本应用目前只开一个 `Workspace` 窗口；
  窗口最小化/被完全遮挡时面板画在不可见窗口里，AppKit 会保持 `NSTerminateLater` 等待（进程保持、不丢数据），
  直到窗口恢复显示作答或进程被杀——未尝试强行激活窗口（限制记在 `docs/PLATFORM.md` §3.5）。
- **验证**：真窗口（2026-12-22 解锁会话）：外部 `NSRunningApplication.terminate()` 干净工程 rc 0 无面板；脏工程进程保持 +
  面板出现（中心亮度 59.29→48.83），鼠标点 Cancel 留窗且截图与之前逐字节相同，再次外部终止 + ⌘D Discard 退出 rc 0 且文件 sha 不变；
  外部终止 + Enter Save 写盘（assets 1→2、clips 2→4）后退出 rc 0；⌘Q（Discard/Save/Escape）、红按钮、Quit 菜单回归 PASS。
  证据 `docs/evidence/p2/appquit14/REPORT.md`。单测：`editroom-platform` 状态机 8 条 + `editroom-app` 外部终止/安全网 9 条
  （app 单测 329→338）。

## D-019 · 2026-12-21 · `Editor::open` 要求绝对路径（issue 41）

- **背景**：`Editor::open` 用 `std::path::absolute(path)` 解析参数，相对路径因此按**进程 cwd** 解析——Finder 启动应用时 cwd 常为 `/`，
  app 的 Open 对话框输入相对路径会落到 `/` 下；Wave 8 的 #30 只把 Save As 改成了「工程文件目录 → `$HOME`」，打开路径仍按 cwd。
- **选项**：(a) 保持 cwd 相对，只在 app 层转换；(b) `Editor::open` 拒绝相对路径，调用方按自己明确的 base 解析（app 用新增的
  `resolve_open_path`：当前工程文件目录 → `$HOME`，与 Save As 同规则；CLI `--open`、脚本 `open`、`editroom-magic --open` 保持各自
  已文档化的 cwd 语义，显式解析并在 stderr 打印解析结果）；(c) 在 `Editor::open` 内隐式使用某个全局状态（cwd/环境变量）做缺省。
- **结论**：(b)。`Editor::open` 只接受绝对路径（相对路径返回 `Unsupported` 错误并说明交给调用方解析）；`resolve_open_path` 是公开 helper，
  与 `resolve_save_path` 共用 `resolve_project_path` 核心（拒绝 Windows 盘符相对路径与无 base 的相对路径）；app 的
  `PendingAction::OpenProject` 在新建 tab 前解析，`open_path_core` 兜底；CLI/脚本/magic 的 cwd 语义与 stderr 输出不变；
  MCP 的 `open_project`/`--project` 本就把参数显式绝对化，契约不变。Open 对话框四语文案与 `docs/E2E.md` 同步。
- **理由**：打开工程不应隐式依赖进程 cwd；`Editor::open` 是 workspace 内部 API（`editroom-editor` 仅本仓消费），
  用户可见的 CLI/脚本/MCP 契约保持不变（CLI/脚本仍 cwd 相对且 stderr 打印解析路径），无需 Owner 预先授权（评审同意此判断）。
  代价是测试/示例里把环境变量或 CLI 路径直接传 `Editor::open` 的调用方须先 `std::path::absolute`（已修三处）。
- **验证**：`project_io` 单测、`tests/project_files.rs` 集成测试、app `content.rs`/`cli.rs` 测试与 `cargo test --workspace`；
  未在 Windows 实机跑盘符相对路径测试。

## D-018 · 2026-12-20 · 国际化：`app.language` 文件开关 + app 层翻译表 + `sys-locale`

- **背景**：Owner 要求增加国际化，首期支持简体中文、繁体中文（台湾用语）、日文、英文。Owner 铁律：行为开关禁止环境变量，一律写设置文件、热加载、界面可见。
- **选项**：(a) 引入运行时 i18n 框架（fluent/gettext 等）与按语言资源文件；(b) 在 `editroom-app` 内建 `enum Key`（399 条）+ 四语穷尽 `match`，`app.language` 走 `editroom-settings`（`system` 默认，系统语言解析用已在 `Cargo.lock` 的 `sys-locale = "=0.3.2"`），`editroom-editor` 命令表与 `editroom-settings::Key.doc` 保持英文不动、app 层按 command id / key 名映射；(c) 改 `editroom-editor`/`editroom-settings` 公开结构加入本地化字段。
- **结论**：(b)。另做三处结构化改造（`toggle_chip(..., is_audio)`、`UiState::status_hold`、`Backend::captions_removing`）取代英文文本判断；`Untitled` 显示标题本地化为「未命名 / 名称未設定」（数据值与默认文件名仍英文）；`system` 由 `sys-locale` 只读系统偏好语言（macOS `CFLocaleCopyPreferredLanguages`）。
- **理由**：不新增运行时依赖/资源加载器，缺译由编译器保证（穷尽 match）+ 测试保证占位符/覆盖；`sys-locale` 精确固定 0.3.2、MIT OR Apache-2.0、只多一行 lockfile、`editroom-app` 保持 `#![forbid(unsafe_code)]`；保持 editor/settings crate 的 GUI-free 与公开 API 契约。
- **跟进（2026-12-20，issue 29，`a6d68ee`）**：Magic 计划预览行与 provider 注记/Search 状态在 app 层结构化本地化（`i18n/magic.rs`；`editroom_magic::describe_edit` 保持英文给 MCP/CLI），Key 399→490；`app.language=system` 每 ≈3 s 重解析系统语言并跟随；后端自由文本清单精确化到 `docs/I18N.md`「未翻译」；Linux CJK 在 colima/Xvfb 四语验证；四语全量上屏 56 张。
- **未决/未验证**：译文为模型按术语表产出、**未经母语者人工校对**（issue 28）；后端 crate 的错误/状态文本与 Magic 计划预览行、provider 状态值、EQ/Blend 名等首批保留英文（`docs/I18N.md` 列明）；Linux/Windows CJK fallback、`system` 运行中跟随系统语言切换未验证，四语真窗口只拍了 core 6 镜头（issue 29）。

## D-017 · 2026-12-19 · Owner 授权把 `main` 推送到本机 walgit（8081 default 实例）

- **背景**：Wave 3 与真上屏测量全部合并后，Owner 问「8081 的 walgit 也没推吗？」——此前 §0 记为「无远端：不建远端、不推送」，
  仓库从未配置过远端。Leader 说明两点后 Owner 回复「授权推送」：① 仓库名未指定，按本地目录名 `editroom-rs`；
  ② 8081 的 default 实例后端是对象存储桶（`[store] backend = "s3"`，R2 兼容端点），推送即把历史与证据发出本机。
- **选项**：(a) 保持不推送；(b) 只推 `main` 到本机 walgit default 实例；(c) 另推 GitHub/GitLab。
- **结论**：(b)。远端名 `origin`，地址 `http://127.0.0.1:8081/gqf2008/editroom-rs.git`（与本机其他仓库同一命名空间约定；
  `auto_create_on_push = true`，首推自动建仓）；只推 `main`，不强推；成员分支合并后即删除，不推。
- **理由**：Owner 明确授权；本机已有针对该主机的 git credential helper，仓库与对话里都不需要出现令牌。
  推送前对全部历史提交做了密钥模式扫描（无命中）；跟踪文件 690 个约 38 MB。
- **修订（2026-12-19，首推完成后）**：Leader 问「后面的合并要不要每次自动推到 8081」，Owner 回复「要」——后续合并
  在干净 `main` 门禁通过后常态推送 `main` 到该实例，不需逐次请示（已写进 `AGENTS.md` §1 授权表、§2 交付流程、§11）。
  范围不变：只推 `main`，强推/改写历史仍逐次确认；(c) 未授权。

## D-016 · 2026-12-18 · P1 评审修复：默认真实编辑器、原子导出、静音播放用系统时钟

- **背景**：四位独立评审对 `team/app-wiring` 提出 P1 问题：默认落在只读 demo 外壳；导出直接 `-y` 覆盖目标；GUI 线程同步
  做 import/open/save；播放器打开失败泄漏线程且每次重播重试；视觉缓存用裸指针身份且不清理；New/Open 丢未保存修改；
  缩放后绘制与命中几何用不同 pps / 行布局差 1 pt 等。
- **选项/结论**：
  - 默认启动：默认走 `EditorBackend(Editor::empty())`，demo 外壳只在显式 `--demo` 时使用（`smoke.sh` / `ui-align.sh`
    显式传 `--demo`）；`--demo` 与工程/导出参数冲突直接报错。
  - 导出：写同目录隐藏临时文件，成功后 rename；已有目标须 UI 确认或 CLI `--overwrite`；永远拒绝工程文件与源素材。
  - GUI 文件操作：import 的 probe、open 读盘、save 写盘+fsync 放到后台线程，经 channel 回 UI 线程应用；
    `reset_with` 旧 `Editor` 的销毁也移到后台线程。
  - 播放器：先建并启动输出流再 spawn worker（失败不泄漏线程）；`PlayerInner::shutdown_and_join` 有 1s deadline；
    后台导入失败缓存，不在每次点播放时重试；暂停/定位只在 `StillFrame::t == playhead` 时采用编辑器静帧。
  - `PlayerOptions::silent`：音频管线仍真实运行（设备打开、欠载计数），但传输时钟改用系统时钟——无声测试/基准不应被
    蓝牙输出设备的 200+ ms 管线延迟拉慢（本机默认输出为 Beoplay EX 时 `playing_two_seconds_tracks_the_wall_clock`
    因此失败）；有声播放仍以音频时钟为主。
  - 工程文件：加载限 ≤64 MiB、拒绝非普通文件，校验 speed/duration/数量范围；保存拒绝目录目标。
- **理由**：每一项都对应一个可复现的失败场景或评审指出的失败路径；修复后均有单测或 CLI/证据链回归覆盖。
- **未验证**：Linux/Windows；交互/键盘/拖拽没有端到端自动回放（由纯逻辑单测覆盖）。

## D-015 · 2026-12-18 · Phase 0 独立评审的处置

- **背景**：四位独立评审（性能 / IO、架构与跨平台、安全 / 内存安全 / 许可证、可行性与基准稳健性）评审了提交 `f2a19c2`，
  结论都是 ACCEPT WITH CHANGES，共 30 条发现：0 条 P0、7 条 P1、23 条 P2。
- **结论**：28 条已解决（改代码并重测、改文档、改脚本，或按评审自己的建议转成 P1 的前置项）；2 条未解决——
  D-1（窗口证据不是验收原文要求的 `screencapture` 截图）和 A-5（上屏数字缺失）。两条都卡在同一件事上：整个任务期间会话锁屏。
  D-1 需要 Owner 决定：(a) 在未锁屏的会话里跑 `scripts/capture-window.sh` 补一张截图；或 (b) 明确接受现有的离屏渲染图替代验收原文。
- **理由**：能改的都改了，并且改完之后把两个 spike 完整重测了一遍，数字、证据和代码对应同一个版本。
  改不了的不含糊过去：按章程的保守分支，这两条记为未解决，不说成已验收。逐条的处置见 `docs/REVIEW-P0.md`。

## D-014 · 2026-12-18 · 单轨 4K60 走软件路径可行；硬解的理由改为多轨余量和功耗

- **背景**：评审 A-1 指出「4K60 软解要 7–8 个核」是算术错误（把全管线的每帧成本当成了「光解码」），而「4K60 必须硬解 + 零拷贝」
  正建立在这个数上。评审之后直接实测：按 60 Hz 的播放节奏，4K60 软解播放是 60.00 fps、进程 CPU 145–163%（一个核 = 100%），
  没有一拍超时（Spike A README）。
- **选项**：(a) 维持原判断，P1 的播放一律先做硬解；(b) P1 的单轨播放用 CPU 上传路径（路径 A），一直到 4K60；
  硬解（FFmpeg 的 VideoToolbox 后端）作为 P1 的前置 spike 和省电优化来做，零拷贝（路径 B）留给 P2 的多轨合成。
- **结论**：(b)。
- **理由**：实测说明单轨不是问题；硬解和零拷贝真正要解决的是多轨叠加与调色时的余量、功耗和低端机器。
  功耗和温度**没有测**（MacBook Air 没有风扇），这是选 (b) 时最大的未知数，列在 `ARCHITECTURE.md` §4.3。
  本条扩展 D-006（D-006 只说到 4K30）。

## D-013 · 2026-12-18 · 锁屏下的播放代价用「模拟播放」测，不用「定时网格」

- **背景**：原先的 `--pace-fps 30` 是「定时器每 33 ms 敲一次、敲一次画一帧」，解码线程不受节制地往前解，
  CPU% 被过度解码抬高（4K30 报 332–407%，按播放节奏其实只要 76–85%）；`missed` 只数「渲染越过槽尾」，
  敲钟时没有新帧的空转不算（评审 A-1、A-3）；`decode` 模式打印「预热 2 秒」却全程计入（评审 A-2、D-2）。
- **选项**：(a) 测法不动，在文档里写清各数字的口径；(b) 重做：定时器每 16.67 ms 敲一拍模拟 60 Hz 刷新，每一拍按时间戳挑该显示的帧，
  解码线程被有界队列节流；报告分别给出 ticks、repeats、skipped、overruns、late ticks；所有模式的预热都不计入，进程 CPU% 统一取测量窗口。
- **结论**：(b)。
- **理由**：要回答的问题是「播放这个片源要多少 CPU」，只有解码跟着播放的节奏走，量出来的才是这个数；
  一个 `missed` 也分不清「重画上一帧」「跳过一帧」「上一帧没画完」。(a) 留下的是一个没人能解释的百分数。
- **代价**：模拟播放不读回像素（4K 读回一帧要 12 ms，60 Hz 放不下），所以它没有 `render` 列，也不经过 GPU 绘制那一步；
  它和真实上屏的差别写在 Spike A README 的「没测到的」一节，上屏数字仍然缺（`ARCHITECTURE.md` §9 U1）。

## D-012 · 2026-12-17 · Spike B 的提示音默认很轻

- **背景**：Spike B 通过默认输出设备播放每秒一次的 1 kHz 提示音，量的是时钟对齐，与音量无关。
- **结论**：默认 `--gain 0.02`（约 −34 dBFS），需要人耳验证时用 `--gain 0.25`。
- **理由**：验证在无人值守、锁屏的会话里进行，大声的提示音会打扰在场的人。
- **事故**：开发中有一个版本在定时模式下跑完测量后没有退出（没有人调用收尾），进程挂着继续播放了约 10 分钟的轻提示音后被发现并终止；
  同步误差数字不受影响。已修复（定时循环结束时收尾并退出），并加了「5 秒没有新帧就结束」的看门狗。

## D-011 · 2026-12-17 · GPUI 的 `test-support` 只用于测量，不进产品构建

- **背景**：锁屏时窗口没有刷新回调，spike 需要 `Window::render_to_image` 自己离屏渲染，这个 API 在 GPUI 的 `test-support` 特性后面。
- **选项**：(a) 把测量代码放进产品 crate；(b) 只在 spike 与 `editroom-app` 的 `evidence` 特性里打开 `test-support`。
- **结论**：(b)。`cargo build --workspace` 会统一依赖特性，所以产品二进制要用 `cargo build -p editroom-app --release` 构建。
- **理由**：产品路径不依赖测试钩子；同时避免为同一份 GPUI 维护两套版本。

## D-010 · 2026-12-17 · spike 作为工作区成员

- **结论**：`spikes/a-video-to-gpui`、`spikes/b-audio-sync` 是 workspace 成员，和产品 crate 共用 `Cargo.lock` 与门禁。
- **理由**：锁同一个 FFmpeg / GPUI 版本，`clippy -D warnings` 和 `fmt` 对 spike 同样生效，评审读到的就是被门禁检查过的代码。
- **代价**：工作区级构建会统一依赖特性（见 D-011）。

## D-009 · 2026-12-17 · 硬解先走 FFmpeg 自带的平台后端

- **背景**：aerodesk 在 macOS 上直接调 VideoToolbox（`videotoolbox` crate），Windows / Linux 走 FFmpeg 的 hwaccel。
- **选项**：(a) 各平台都用 FFmpeg 的后端（`h264_videotoolbox`、`h264_d3d11va`/`dxva2`、`h264_vaapi`）；(b) 照 aerodesk，macOS 直连 VT。
- **结论**：P1 先做 (a)；VT 直连作为备选。
- **理由**：编辑器需要 seek、容器 extradata、多路解码，(a) 全部复用同一套 FFmpeg 代码；(b) 只在实时流上被验证过，没有 seek。
  aerodesk 记录的坑（参数集没变就不重建会话、剔除非 VCL NAL、硬解时 `thread_count = 1`、stride 对齐、EAGAIN 的符号）在 (a) 下同样适用或由 FFmpeg 内部处理，逐条写进了 `ARCHITECTURE.md` §4.2。

## D-008 · 2026-12-17 · 不启用 Jev 决策模型

- **结论**：章程 §6 的 `<DECISION_MODEL>` 留空；需要授权的事项直接向 Owner 提出。
- **理由**：Owner 的硬约束「不调用付费 AI 服务」。

## D-007 · 2026-12-17 · 导出默认走 ffmpeg 独立进程

- **选项**：(a) 进程内用 libavcodec 编码；(b) 起 `ffmpeg` 子进程，管道送原始帧。
- **结论**：(b) 为默认，(a) 作为只在链接自家 LGPL 构建时才启用的快路径。
- **理由**：与原版「FFmpeg 作为独立程序」的许可思路一致；进程边界让用户自带的任何 ffmpeg 构建都不会与 MIT 代码链接。
  代价是管道带宽（4K BGRA 约 1 GB/s），所以送 NV12 而不是 BGRA。

## D-006 · 2026-12-17 · 视频显示面的三条路径

- **结论**：P1 全平台用 CPU 上传路径（`paint_image`）；macOS 的节目监视器换成「`NativeView` + 自有 Metal 管线」；
  GPUI 自带的 `surface` 零拷贝原语不作为产品路径。
- **理由**：实测 CPU 上传路径在 Release 下足够 1080p30 / 4K30 的软解播放；GPUI 的 `surface` 着色器写死 NV12 全范围 + BT.601，
  颜色不对，编辑器不能用它。细节见 `ARCHITECTURE.md` §3.2。
- **修订（2026-12-18）**：路径 A 的适用范围按实测扩展到**单轨**的 4K60，见 D-014；
  路径 B（`NativeView` + 自有 Metal 管线）随之挪到 P2，跟多轨合成器一起做。

## D-005 · 2026-12-17 · 音频输出用 cpal，声音为主时钟

- **结论**：`cpal = 0.18.2`；播放时钟由音频输出回调锚定，画面向声音对齐。
- **理由**：原版也是声音驱动画面；实测 60 秒里每帧相对音频时钟的误差 p95 约 2 ms、回调间隔的抖动 p95 0.01 ms（Spike B）。
  这个误差量的是抖动，不是绝对对齐；绝对对齐的校准列在 `ARCHITECTURE.md` §9 U2（2026-12-18 按评审意见改写）。

## D-004 · 2026-12-17 · FFmpeg 绑定与功能裁剪

- **结论**：`ffmpeg-next = 9.1.0`，只开 `codec`、`format`、`software-scaling`、`software-resampling`；不链接 `avfilter`、`avdevice`。
  软件编码回退不用 `libx264` / `libx265`（GPL）。
- **理由**：只用 LGPL 的库；减少链接面。`avfilter` 以后需要时再开（它本身也是 LGPL，但要一起评估构建选项）。

## D-003 · 2026-12-17 · 锁屏下的性能验证用离屏模式，真实上屏列为未验证

- **背景**：验证时会话锁屏（`CGSSessionScreenIsLocked = true`，自 19:05:28），GPUI 在窗口被遮挡时暂停刷新回调，
  `screencapture` 报 `could not create image from window`。
- **选项**：(a) 等人解锁；(b) 用定时器驱动同一套绘制 + 渲染代码，读回像素，测出「不限速吞吐」与「30 fps 网格上的达成率」；(c) 用推断的数字冒充上屏结果。
- **结论**：(b)，并把 (a) 需要跑的命令原样留在 `run_all.sh` 里（`realtime` / `max` / `upload` / `live` 模式），在所有文档里把真实上屏标为未验证。
- **理由**：不阻塞交付，也不造假。(c) 不考虑。
- **修订（2026-12-18）**：这里的「30 fps 网格上的达成率」已被「模拟播放」取代，见 D-013；「不限速吞吐」不变。

## D-002 · 2026-12-17 · GPUI 必须启用 `font-kit`

- **背景**：离屏渲染出来的窗口没有任何文字；GPUI 只打了一条 WARN。
- **结论**：`gpui_platform = { version = "=0.3.0", features = ["font-kit"] }` 作为工作区依赖。
- **理由**：没有它 macOS 上不加载系统字体。这条写进了 `AGENTS.md` 的构建前提。

## D-001 · 2026-12-17 · GPUI 用 crates.io 的 0.3.0，钉 Rust 1.100.0，不退回 git 依赖

- **背景**：首次构建连吃两个错误：
  1. stable 1.99.1：`error[E0658]: use of unstable library feature trim_prefix_suffix`（`gpui-macros-0.3.0`）。
  2. `error: cannot execute tool 'metal' due to missing Metal Toolchain; use: xcodebuild -downloadComponent MetalToolchain`（`gpui_platform_apple` 的 build script）。
- **选项**：(a) 修环境后继续用 crates.io；(b) 改用 Zed 仓库里 gpui 的 git 依赖（锁 rev）。
- **结论**：(a)。`rust-toolchain.toml` 钉 1.100.0（本机已装；`str::trim_prefix(char)` 在 1.100 稳定）；
  Metal 工具链其实已经作为系统组件安装，只是 cryptex 没挂载，`xcodebuild -showComponent MetalToolchain` 触发挂载后即可编译，**没有下载任何东西**。
- **理由**：(b) 解决不了这两个问题（同样的宏、同样的 build script），还会引入对 Zed 仓库某个 rev 的长期依赖。
- **遗留**：上一个代理留下的骨架里把依赖写成了 `gpui-platform`（实际包名 `gpui_platform`），`cargo fetch` 都过不了；已改正。
