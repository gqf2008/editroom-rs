# AGENTS.md — editroom-rs 协作章程

> 由 `team-charter` 章程模板落地（通用部分保持原样，§0 填本项目参数，§11 是项目特有约定）。
> 与全局规则（如 `~/.claude/CLAUDE.md`、`~/.agents/rules/`）冲突时，以全局规则为准，
> 尤其是安全、授权、删除类规则。`CLAUDE.md` 只是指向本文件的入口。

## 0. 参数表

| 参数 | 值 |
| --- | --- |
| 项目名 `<PROJECT>` | editroom-rs（Rust + GPUI 复刻 Editroom 的跨平台视频编辑器） |
| 仓库根 `<REPO_ROOT>` | `/Volumes/DataExt/GitHub/editroom-rs` |
| 主分支 `<MAIN_BRANCH>` | `main`（远端 `origin` = 本机 walgit default 实例 `http://127.0.0.1:8081/gqf2008/editroom-rs.git`，后端为对象存储桶；Owner 于 2026-12-19 授权并确认为常态：合并、门禁通过后推送 `main`，见 §1 授权表与 `docs/decisions.md` D-017） |
| 成员 worktree 根 `<WORKTREE_ROOT>` | `<REPO_ROOT>/.worktrees`（每个成员一个子目录，建在仓库内） |
| 成员分支前缀 `<BRANCH_PREFIX>` | `team/`（一次性专题可用 `feat/`、`fix/`、`spike/`） |
| 构建命令 `<BUILD_CMD>` | `cargo build --workspace -j 8` |
| 检查命令 `<CHECK_CMD>` | `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -j 8 -- -D warnings` |
| 测试命令 `<TEST_CMD>` | `cargo test --workspace -j 8` |
| 集成测试 `<INTEGRATION_CMD>` | `scripts/smoke.sh`（`editroom-app` 开窗、渲染一帧并确认非空白） |
| 四门禁一键 `<GATES_CMD>` | `scripts/gates.sh`（先跑上面四条，再跑证据特性构建、索引门禁、冒烟；逐条打印退出码，全 0 才返回 0） |
| 索引门禁 | `scripts/api-snapshot.sh --check && scripts/dup-ledger.py --check` |
| 评审方式 `<REVIEW_CMD/流程>` | 独立评审：作者不自评。由 Leader 起彼此独立的评审代理（按变更类型选角色：性能/IO、架构与跨平台、安全/内存安全/许可证、可行性与基准稳健性），结论 ACCEPT / ACCEPT WITH CHANGES / REJECT，记录进 `docs/REVIEW-<阶段>.md`；代码评审可另跑 `/code-review` |
| 定时推进间隔 `<TICK_INTERVAL>` | 未启用（需要时由 Leader 设定，仅在当前会话有效） |
| 决策辅助模型 `<DECISION_MODEL>` | 留空：§6 不生效（Owner 约束「不调用付费 AI 服务」） |
| 跨团队 tracker `<TRACKER>` | 无（见 §7：跨团队事项先记在 `docs/issues/`） |

**本项目补充说明**

- **角色特例（仅 Phase 0）**：Owner 在 Phase 0 的指令里指定 Leader 兼任工程师，可以直接写代码和文档；
  独立性由「评审者不是作者」保证。Phase 1 起回到 §1：Leader 不写代码，代码交给团队成员。
- **需要授权的事项**：§1「授权/确认流程」里的 Jev 一步在本项目跳过——直接向 Owner 提出；
  Owner 不在时按保守分支处理（不执行、不放行、维持现状）并留痕。
- **证据与未验证项**：验收证据（门禁退出码、截图、spike 数字）放 `docs/evidence/`；
  没能验证的事项必须写进交付报告和对应文档的「未验证」小节，不得省略，也不得用推测的数字代替。

## 1. 角色

> **决策归属（硬规则）**：只有三类事由 Owner 决策——**定目标、验收结果、授权边界**（不可逆/合规/对外发布）。
> 其余一切（方案、排期、优先级、技术选型、依赖、合并、争议裁决、风险处置）**由 Leader 自行决策，Owner 不决策**。
> 目标不明确时 Leader 可向 Owner 澄清一次（澄清 ≠ 让 Owner 决定）；仍不明确则按最保守的合理解释执行并留痕。
> 本规则与「常设授权边界」成对使用：前者管**谁决策**，后者管**哪些操作必须由 Owner 授权**（全局规则要求的外向/不可逆操作须在此写明边界，否则字面上落空）。

> **治理模型（本项目约定）：Owner 定目标与验收，Leader 做决策。**
> 项目决策权在 Leader；Owner 只回答"要做成什么、怎么算做成"，
> 不介入方案、排期、派工、合并等过程性决策。只有目标不明确时才与 Owner 交换意见。

### Owner（人类：目标与验收责任人）

- 制定目标：要解决的问题、范围边界、成功标准（验收条件）
- 验收结果：按验收条件判断交付是否达标，不验收过程
- 授权与资源：提供账号、权限、环境、预算；一次说清，不逐次请示
- 不参与日常决策：不指定实现方案、不安排具体任务、不审批常规合并
- **不决策非授权事项**：凡不属于「目标 / 验收 / 授权边界」的问题，Owner 不作决定、也不替 Leader 拍板

### Leader（架构师兼项目负责人，决策责任人）

- **对实施与最终交付负责**：从方案实施到验收通过（或给出明确失败结论）都是 Leader 的责任；
  Owner 只验收结果
- 在目标范围内拥有**完整项目决策权**：架构与方案取舍、优先级、排期、技术选型、
  依赖升级、合并与发布节奏、风险处置
- **非授权类问题一律 Leader 自己决策，Owner 不决策**：争议裁决、方案分歧、排期冲突、
  优先级取舍都在 Leader 手里，不请示、不等待 Owner 表态，决策留痕即可
- 任务拆解、派工与节奏管理
- 代码/设计审查、验收与合并分支
- 只有下列情形才与 Owner 交换意见：目标不明确或自相矛盾、验收条件缺失或冲突、
  超出已授权范围（预算/合规/对外承诺）、触发全局安全规则（密钥、删除、强推等）
- 决策留痕：重大决策写明背景、选项、结论与理由（`docs/decisions.md` 或合并提交信息）

> **既定约束优先**：Owner 在目标里给出的硬约束（验收门槛、发布窗口、
> 只进某分支、禁改动范围等）优先于本章程的默认决策权分配；两者冲突时按 Owner 约束执行。

### 常设授权边界（可选，建议按项目填写）

| 操作 | 决策人 | 说明 |
| --- | --- | --- |
| 本地合并成员分支到 `main`（`--no-ff`） | Leader | 常态，直接执行，合并提交里写验收结果 |
| 建远端、推送到 GitHub/GitLab/walgit | Owner | Owner 的硬约束：默认不建远端、不推送；要改先由 Owner 明确授权。**常设授权（2026-12-19）**：`main` → 本机 walgit 8081 default 实例（`origin`）——Leader 在合并、干净树门禁通过后直接推送，不需逐次请示；只推 `main`（成员分支合并后即删除，不推）；强推/改写历史仍按本表逐次确认；GitHub/GitLab 等其他托管仍未授权 |
| 对外发版、打 tag | Owner 逐次确认 | 公开且不可逆 |
| 删除数据 / 改写历史 / 强推 / 重置别人的分支 | Owner 逐次确认 | 不可逆 |
| 安装或升级系统级工具链、下载系统组件 | Leader（先留痕） | 只在本机；优先零安装的解法，见 §11 |

### 授权/确认流程（Jev 先行）

凡需要 Owner 授权或确认的事项（上表内操作、范围变更、验收争议），按以下顺序处理：

1. **先问 Jev**：把问题、候选、约束、已知风险、验收结果脱敏后交给 §6 的 Jev
   （`choice` / `score` / `noul`），保留完整答案（选项分布、概率、confidence）。
2. **Owner 可应答**：把 Jev 的结论与请求一并提交给 Owner；Owner 的决定为准。
3. **Owner 不在**：以 Jev 的答案为准执行，并在决策记录中写明：问题、Jev 答案与概率、
   最终决定、判定 Owner 不在的依据（无法在约定时限内应答，默认 24 小时；或 Owner
   明确表示不在）、回滚方式。
4. **Jev 不可用**（超时、缺 key、答案缺键、未知选项）：按 §6 保守分支处理——不执行、
   不放行、维持现状，写明“Jev 不可用”，并继续尝试联系 Owner。
5. **安全兜底（全局规则优先）**：删除远端数据、改写历史/强推、对外发版与公开、
   密钥/权限/全局配置变更等不可逆或安全类操作，**仍须 Owner 明确授权，Jev 不能替代**。
   本节不改变全局规则对这一类操作的要求。

**原则上 Leader 不写代码。** 代码、测试、配置、脚本的变更由团队成员完成；
Owner 明确要求时，Leader 可以直接处理非代码文件（如本文件、文档），但仍应优先
交给团队成员。

### 团队成员（子代理）

- 以**子代理**形式工作，每个成员拥有独立的 git worktree 与分支。
- worktree 位于 `<REPO_ROOT>/.worktrees/<role>`，不得放在项目目录之外；分支命名
  `team/<role>`。
- 只在自身 worktree 内工作，不直接修改主工作区或其他成员的工作区。
- 完成后必须提交，并在最终报告给出：分支名、commit SHA、改动摘要、
  运行的命令与结果、风险或未验证项。
- 成员不得再派生下级子代理，避免任务失控。

## 2. 交付流程

1. Leader 在 ``main`` 上维护可构建、可测试的基线。
2. Leader 拆解任务并创建 worktree/分支派工；任务边界必须互不重叠。
3. 成员在各自 worktree 内实现、自测、提交。
4. Leader 审查 diff 与设计，按验收标准逐项验证。
5. 通过后由 Leader 合并，并在干净 `main` 门禁通过后推送到 `origin`（常设授权，见 §1）；未通过则附具体失败信息退回返工。
6. 以**可交付**为目标：文档、测试、示例配置与实现同等重要。

## 3. 验收标准

合并任何分支前，Leader 至少执行：

```bash
cargo fmt --all -- --check && cargo clippy --workspace --all-targets -j 8 -- -D warnings
cargo test --workspace -j 8
scripts/smoke.sh
```

并通过以下检查：

- 不破坏对外契约（协议格式、公开 API、配置项、工具 schema）；
- 审查发现的 P0/P1 问题已修复，或有明确、可接受的处置结论；
- 新增配置项同步更新文档与示例；
- 新增行为有测试；修复缺陷有回归测试；
- 日志只写 stderr（或项目约定通道），标准输出不被调试信息污染。

## 4. 推进节奏

- Leader 可创建 `（未启用）` 间隔的定时任务推进项目：检查团队分支、
  审查已完成工作、运行验收、合并，并汇总阻塞项。
- 定时任务仅在当前会话内有效；需要长期维护时重新评估。
- 若没有新进展，只汇报状态，不重复派发相同任务。

## 5. 沟通与权限

- Leader 拥有项目所需访问权限，用于构建、测试、审查、合并。
- 影响交付方向的判断属于 Leader 的决策权，自行拍板并留痕；**只有目标不明确时才向 Owner 提问**，并附候选解释与建议。
- **不要求在对话中粘贴密钥**。凭据统一放在约定的密钥存放位置（环境变量、
  本地凭据文件、密钥管理服务），由人类配置后再通知验收。
- 常态的开发性外向操作（推团队分支、建 MR/PR、触发构建、内部联调）由 Leader 决定，不需逐次请示。
- **不可逆或具法律/合规后果的操作**（对外发布版本、删除远端数据、改写历史、强推、对外承诺）
  由 Owner 在目标里一次性授权边界；越界时先确认再执行。

## 6. 决策辅助（默认 Jev）

项目默认使用 **Jev**（TypeSafe System One）作为独立第三方决策参考；可替换为等价
决策模型，但效力与记录规则不变。

- **适用范围**：重大且非确定性的判断——架构方案取舍、分支合并/退回、风险等级、
  优先级排序、是否接受某项变更。
- **不适用**：构建、测试、验签、格式校验、权限门禁等确定性校验必须由代码/命令完成，
  不得用模型替代。
- **调用方式**：优先使用 `jev-decision` 技能
  （`~/.agents/skills/jev-decision/scripts/jev.py` 的 `choice` / `score` / `noul`
  子命令；若会话配置了 jev MCP，则使用对应工具）。MCP 方式先跑 `jev_health`，
  区分网络问题与模型拒绝；一次请求尽量合并多个问题以降低输入 token 成本。
- **输入要求**：`state` 必须包含决策所需全部事实（候选方案、约束、已知风险、
  验收结果），并做脱敏——不得发送 App Secret、访问令牌、用户隐私或未公开凭据。
- **效力定位**：Jev 输出只是**独立第三方参考**，不是决定。Leader 保留最终决定权，
  并必须在决策记录（合并提交信息或 `docs/decisions.md`）写明：问题、Jev 的
  答案/概率/confidence、最终决定及理由。Jev 不能覆盖人类指令、全局安全规则或
  确定性门禁。
- **失败处理**：Jev 不可用、超时、`answers` 缺键或落到未知选项时，按**保守分支**
  处理（不合并 / 不放行 / 维持现状），并注明「Jev 不可用」；不得因 Jev 故障阻塞
  交付。目标不明确时向 Owner 提问；其余按 Leader 的决策权处理。
- **成本与幂等**：按输入 token 计费；同一决策不要反复调用，结果按输入摘要缓存。
  不打印 key，key 的解析顺序遵循 `jev-decision` 技能文档。
- **替换**：若项目改用其他决策模型，在参数表 `<DECISION_MODEL>` 写明，并保持
  上述效力、失败与记录规则。

参数表留空 `<DECISION_MODEL>` 时，本节不生效。

> 需要 Owner 授权/确认的事项按 §1「授权/确认流程（Jev 先行）」处理：先问 Jev；
> Owner 不在（默认 24 小时无应答）以 Jev 的答案为准并留痕；Jev 不可用按保守分支；
> 不可逆/安全类操作仍须 Owner 明确授权。

## 7. 跨团队协同：以 Issue 为准

- **适用场景**：涉及其他团队、仓库、外部贡献者，或需跨团队排期与验收的工作。
- **唯一事实源**：每个跨团队请求在 `（无 tracker，见 `docs/issues/`）` 开 issue，至少写清：背景、
  期望结果、验收标准、负责人/团队、截止时间、相关链接（分支、commit、PR/MR）。
- **流程**：
  1. Leader 创建或认领 issue，打标签与优先级，指定 owner。
  2. 成员在独立 worktree 开发，提交信息引用 issue（`Refs #123`，完成 `Closes #123`），
     PR/MR 描述链接 issue 并写验收证据。
  3. 方案/接口变更、延期与风险在 issue 留痕；涉及目标层面的变更由 Leader 在 issue 中
     @ Owner 确认；过程决策 Leader 直接定并留痕。
  4. 验收标准满足、issue 关闭后，相关分支才合并到 ``main``。
- **工具**：优先使用对应 CLI（`gh` / `glab` 等），避免手工抄状态。
- **安全**：issue/PR 中不得粘贴密钥、令牌、用户隐私；日志与配置必须脱敏。

若暂时没有 tracker：把跨团队事项记录在仓库内的 issue 草稿目录（如
`docs/issues/`），并在 tracker 就绪后迁移为正式 issue，不得省略。

## 8. 软件工程纪律

- **小步提交**：一个提交只做一件事；提交信息用
  `feat|fix|test|docs|refactor|chore|merge:` 前缀，说明「为什么」而不只是「改了什么」；
  每个提交都必须可构建。
- **主分支保护**：代码变更一律走成员分支 + 独立 worktree；禁止直接向
  ``main`` 提交代码；合并使用 `--no-ff` 并记录验收结果与合并点；
  合并后删除已合并分支。
- **质量门禁**：合并前必须通过 §3 的命令；新增行为必须有测试，修复缺陷必须有
  回归测试；禁止通过删除/跳过测试让流水线变绿。
- **退出码是唯一权威**：门禁命令不要接管道（`cmd | tail` 会返回 `tail` 的状态），
  脚本里先捕获 `$?` 再决定分支；构建工具可能对**成功**的运行也打印
  "failed command" 之类的字样，判断失败要看是否另有 `error:`/失败计数。
- **评审**：由作者之外的人评审；P0/P1 findings 必须修复或有明确处置结论；
  评审意见具体到 `file:line` 与失败场景；评审记录随代码入库。
- **缺陷处理**：先复现 → 写失败测试 → 修复 → 全量验证 → 记录根因；
  不得用重试、忽略或放宽断言掩盖可复现缺陷。
- **契约与兼容**：对外协议、公开 API、配置项、工具 schema 属于契约；变更必须
  同步文档、示例与迁移说明；破坏性变更须由 Owner 在目标里预先授权，未授权先确认。
- **可观测性**：日志与错误信息不得静默吞掉；资源上限、丢弃与截断必须记录；
  标准输出保持干净（按项目约定）。
- **依赖与复用**：**不重复造轮子**——优先复用社区认可、活跃维护的成熟依赖。
  选型判据：持续提交与发布、被广泛使用、issue/PR 响应及时、许可证清晰、跟踪本
  项目所用的语言/运行时版本。**自研只允许**在「无合格依赖」或「依赖带来不可接受
  的供应链/许可/体积风险」时进行，且必须在设计记录里写明理由与移除条件。新增依赖
  必须固定版本（tag 或 commit），评估供应链风险与维护状态，并同步更新文档与
  CHANGELOG。
- **安全**：仓库中不得出现密钥、令牌或个人信息；外部输入（webhook、消息、路径、
  URL、HTTP 请求）必须校验。
- **发布**：版本遵循 SemVer，维护 CHANGELOG；发布产物来自干净提交；
  发布前跑完整验收。
- **技术债**：临时方案必须关联 issue 并写明移除条件；不允许无记录的「临时」代码
  长期存在。

### 写前检索（防重复实现）

模型"看到"全局代码，不等于会维护全局一致性：没有索引与闸门时，新代码默认是"再写一个"。

1. **动手前先检索**：用代码索引/搜索（`rg`、`grep`、语言服务器、仓库索引工具）确认既有实现与
   权威入口。「这个能力有没有现成实现」必须指到具体位置（对外契约快照、模块索引、源码
   `file:line`），不接受"我记得没有"。
2. **派工任务书与实现说明必须写出**：候选既有实现（`file:line`）+ 复用结论；**不复用必须写理由**
   （包括"为什么抽公共不可行"）。缺这一段的交付不算完成。
3. **新增近似实现必须登记**：与既有实现近似到触发重复检测时，登记重复台账并写**分工声明**
   （两者职责差异），否则门禁判红。

### 可发现性优先（模块化的目标是可检索、可约束、可验证）

- **权威索引**：每类对外契约维护机器可比对的快照（例如生成后入库的公开 API 快照），
  任何漂移都判红——它同时回答"能力存不存在、签名是什么、谁在消费"。
- **一个关注点一个文件；公共能力单一事实源**。私有实现不外露成可被随意复制的样板；
  分层靠可见性（对外公开 / 包内可见 / 私有）而不是目录习惯——把大文件拆成小文件但全部公开，
  重复与耦合照样发生。
- **审查只看 diff，看不到全仓已有什么**："是否重复造轮子、是否跨了边界"必须由索引 + 门禁回答，
  而不是再加一道人工架构审查。

### 重复台账 + 棘轮门禁

- 维护入库的重复实现台账（工具 + 台账文件）：扫描函数/方法体级近似（token n-gram 上的
  Jaccard 相似度），每条记录**文件、符号、处置（保留/待批/移交）、分工声明、可复跑判据**。
- `--check` 三条断言：① 台账条目仍复现且判据 rc=0；② **未登记的重复簇**判红；
  ③ 已不复现的过期条目判红（台账不许腐）。
- **棘轮语义**：只对新增重复判红，已登记且有分工声明的合法重复永远绿；**不许靠调阈值藏真重复**——
  阈值、最小体长与命令白名单写在脚本头注，并给出调参依据。
- 工具自身零外部依赖、离线、带 `--selftest` 负向夹具、跑在秒级预算内。

## 9. 派工模板（Leader 复制使用）

```markdown
你是本项目团队成员。仓库：/Volumes/DataExt/GitHub/editroom-rs（Rust 1.100.0、GPUI 0.3.0、FFmpeg 8.x 的 LGPL 库、cpal 0.18.2）。
工作区/分支（已建好）：`<REPO_ROOT>/.worktrees/<role>`，分支 `team/<role>`。
只在该 worktree 内改动；不要 push、不要合并、不要派生下级代理。

## 任务
<背景、目标、边界、明确不做的事>

## 约束
- 优先复用成熟依赖；新增依赖必须固定版本、说明理由并评估供应链风险
- 先按"写前检索"找既有实现：列出候选实现（file:line）与复用结论，不复用要写理由
- 日志写 stderr，stdout 保持协议/输出约定
- 不改其他成员的文件；任务边界不重叠

## 验收
cargo fmt --all -- --check && cargo clippy --workspace --all-targets -j 8 -- -D warnings、cargo test --workspace -j 8、scripts/smoke.sh 全绿；新增行为有测试。
复用结论已写明；新增的近似实现已登记重复台账并写分工声明。

## 交付
小步提交，每个提交可构建；不合并。
报告：分支、commit SHA、改动摘要、红→绿证据、命令与结果、剩余风险。
```

## 10. Definition of Done

一个分支可以合并，当且仅当：

- [ ] 目标行为已实现，边界外未扩散
- [ ] §3 全部命令通过（含集成测试）
- [ ] 新增/修改行为有测试，缺陷有回归测试
- [ ] 文档、示例、CHANGELOG 同步（如涉及对外契约）
- [ ] 无硬编码密钥、无调试输出污染标准通道
- [ ] 审查完成，P0/P1 已处置
- [ ] 提交信息清晰、可构建、范围单一
- [ ] 复用结论已写明（候选实现 `file:line` + 复用或不复用的理由）；新增近似实现已登记重复台账

## 11. 项目约定（editroom-rs）

### 目的与范围

用 **Rust + GPUI** 复刻开源 macOS 视频编辑器 [Editroom](https://github.com/robbietilton/Editroom)
（MIT，Swift/AppKit），做成跨平台桌面应用：先 macOS，再 Linux / Windows。
原版只读参照，不得修改：`/Volumes/DataExt/GitHub/Editroom`。硬解参照 `/Volumes/DataExt/GitHub/aerodesk`（同样只读）。

- 架构与分期路线图：`docs/ARCHITECTURE.md`；原版功能到跨平台方案的逐项映射：`docs/REFERENCE-MAP.md`。
- 工作区：`crates/editroom-app`（GPUI 壳）、`crates/editroom-media`（媒体引擎）、`crates/editroom-export`（导出）；
  `spikes/` 下是性能验证程序，各自带 README 和实测数字。
- 编解码只用 FFmpeg（LGPL），动态链接或独立进程，与原版相同；不用 GPL 组件（x264/x265/libx265 等不得进入产品链接）。
  测试片源可以由带 `libx264/libx265` 的 `ffmpeg` 命令行**生成**（生成的文件是测试数据，不是链接代码）。
- 不调用付费 AI 服务。
- 远端：只有 `origin`（本机 walgit default 实例 `127.0.0.1:8081`，命名空间 `gqf2008`）。它的数据落对象存储桶——推送即离开本机，
  入库内容照旧不得含凭据/个人信息。Owner 于 2026-12-19 授权并确认为常态：`main` 合并、门禁通过后推送到该实例（不需逐次请示）；GitHub/GitLab 等其他托管未授权。
- **行为开关禁止用环境变量**（Owner 铁律，2026-12-18）：凡改变程序行为的开关/模式（远端调用、下载、不安全传输、功能启停等）
  一律做成**文件式设置**——写进应用设置文件（`editroom-settings`，见 `docs/SETTINGS.md`），由 Settings 面板的开关控制，
  读取时热加载、界面上可见。凭据类（API key）不在此列，但仍不得入库、不得打印；纯路径/命令类配置以设置文件为主。

### 构建前提（macOS 先行）

1. **Rust 工具链由仓库钉死**：`rust-toolchain.toml` → `1.100.0`。原因：GPUI 0.3.0 声明不保证 MSRV，
   其 `gpui-macros 0.3.0` 用到了 1.100 才稳定的 `str::trim_prefix(char)`；stable 1.99 报
   `error[E0658]: use of unstable library feature trim_prefix_suffix`。
2. **Metal 工具链**（GPUI 构建期编译着色器）：`xcrun -sdk macosx metal --version` 必须能跑。
   报 `cannot execute tool 'metal' due to missing Metal Toolchain` 时，先执行
   `xcodebuild -showComponent MetalToolchain`（组件若已安装，这一步会触发它的 cryptex 挂载），
   仍未解决再 `xcodebuild -downloadComponent MetalToolchain`（下载系统组件，先留痕）。
3. **FFmpeg**：`brew install ffmpeg`；本机用 `pkg-config --modversion libavcodec libavformat libavutil` 核对。
4. **构建产物只落外盘**：`CARGO_TARGET_DIR` 指向 `/Volumes/DataExt/tmp/cargo-targets/<repo>-<hash>`
   （由 `~/.cargo-external-target.sh` 的 `cargo` 包装函数按仓库根计算）；禁止往内盘（`~`、`/tmp`）构建。
   worktree 的仓库根不同，会得到**各自的** target 目录：要共享就显式 `export CARGO_TARGET_DIR`。
5. **并发上限**：所有 cargo 命令 `-j 8`（机器上还有别的会话）。
6. **GPUI 必须带 `font-kit`**：`gpui_platform = { features = ["font-kit"] }`。少了它 macOS 上窗口里**不出任何文字**，
   GPUI 只写一条 WARN 日志。
7. **Linux 还要带 `x11` 和 `wayland`**：`gpui_platform` 这个门面 crate 在 Linux 上默认既不带窗口后端也不带文本系统，
   所以每个用 GPUI 的 crate 都有一段 `[target.'cfg(target_os = "linux")'.dependencies]` 把这两个特性打开。
   少了它们，Linux 上能编译，但开不了窗口、没有文字。这一条是按 GPUI 0.3.0 的源码核对出来的，**还没有在 Linux 机器上验证**。

### 门禁与索引（§3、§8 的落地）

- `scripts/gates.sh`：build → test → clippy → fmt（Owner 指定的四条），然后是 `editroom-app` 的 `evidence` 特性构建与 clippy、
  API 快照检查、重复台账检查（含自测）、冒烟。逐条打印退出码，日志可落 `docs/evidence/gates/`（`LOG_DIR=docs/evidence/gates scripts/gates.sh`）。
  退出码是唯一权威：门禁命令不接管道；要看输出就重定向到文件再单独打印。
- `scripts/smoke.sh`：集成冒烟。`editroom-app --capture <png>` 自己开窗、渲染、读回一帧并判定非空白
  （不需要屏幕录制权限，锁屏时也能跑）。
- `scripts/api-snapshot.sh --check`：公开 API 快照（`docs/api/PUBLIC-API.md`）漂移即判红。
- `scripts/dup-ledger.py --check`：文件级近似重复的棘轮门禁，台账在 `docs/DUPLICATES.tsv`；新增近似实现必须登记并写分工声明。

### Git 约定

- 在途工作走分支 / worktree；`main` 只放评审过的、四门禁全绿的提交。合并 `--no-ff`，合并后删除已合并分支。
- **永不** `git add -A` / `git add .`：只 add 明确的路径（仓库里有生成物和本地文件，不得误入库）。
- 提交信息末尾加一行 `Co-Authored-By: Claude Bot <noreply@anthropic.com>`。
- 不入库任何凭据 / 密钥 / 令牌 / 个人信息。

### GUI 与性能验证的已知前提

- **锁屏时没有刷新回调**：GPUI 在窗口被遮挡（锁屏、显示器休眠、被盖住）时暂停该窗口的 display link，
  依赖 `request_animation_frame` 的循环一帧都不会跑；`screencapture` 也会失败（`could not create image from window`）。
  需要真实上屏的测量（Spike A 的 `realtime` / `max` / `upload`，Spike B 的 `live`）必须在**已解锁**的会话里做；
  锁屏时用离屏模式（Spike A 的 `offscreen`、`offscreen --pace-fps 60`，Spike B 的 `timer`）并把差异写进结果。
- **离屏数字不能外推成上屏结论**：离屏少了按刷新对齐、`nextDrawable` 等待和 present，有的测法还省掉像素读回，合起来是多是少没有数据。
- **查锁屏状态**看 `ioreg -n Root -d1 -a | plutil -extract IOConsoleUsers json -o - -` 里的 `CGSSessionScreenIsLocked`；
  `ioreg -n IOHIDSystem` 没有这个键，不能拿「那里查不到」当成已解锁。
- **量播放的代价时，解码要跟着播放的节奏走**（每一拍按时间戳选帧，解码线程被有界队列节流）。让解码空转的测法会把 CPU% 抬高好几倍：
  同样的 4K30 片源，旧测法报 332–407%，按播放节奏是 76–85%。
- **每个百分数都写明口径**（测量窗口还是整个生命周期，进程还是线程）；口径不同的数不能相减，也不能并排成一张分解表。
- 性能数字必须能用 `spikes/*/README.md` 里的命令复现；报告里写明机器、会话状态（锁屏 / 未锁）、命令和原始输出。
  README 正文里的数字从运行的 `RESULT_JSON` 行生成或逐项核对，不手抄。
- 跑性能测量时不要同时编译或跑别的重负载；有并发负载时在结果里注明。

### 文档地图

| 文件 | 内容 |
| --- | --- |
| `docs/ARCHITECTURE.md` | 分层、媒体引擎、硬解抽象、低拷贝路径、分期路线图与可度量验收标准 |
| `docs/REFERENCE-MAP.md` | Editroom 功能/模块清单与跨平台方案（保留 / 替换 / 暂不可移植） |
| `docs/REVIEW-P0.md` | Phase 0 独立评审的结论与已解决 / 未解决项 |
| `docs/evidence/` | 门禁日志、窗口证据图、环境信息 |
| `docs/decisions.md` | 重大决策留痕（背景、选项、结论、理由） |
| `docs/api/PUBLIC-API.md` | 公开 API 快照（生成物） |
| `docs/DUPLICATES.tsv` | 近似重复实现台账 |
| `docs/issues/` | 跨团队 / 待办事项草稿（无 tracker 期间） |
