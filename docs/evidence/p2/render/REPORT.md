# editroom-render — P2 CPU 合成器与合成导出证据报告

分支：`team/video-render`（worktree `/Volumes/DataExt/GitHub/editroom-rs/.worktrees/video-render`，基于 main `d55b3ff`）。
范围：新 crate `crates/editroom-render/**`（含 examples / tests）、根 `Cargo.toml` members、`docs/api/PUBLIC-API.md` 快照、`docs/evidence/p2/render/**`。
未改动其他 crate 源码，未接入 app（Wave 2 由 ui-parity 接）；未 push / 合并。

机器/环境：Apple M4（10 核，16 GB），macOS 27.2.1（27.2.1/26B131），Rust 1.100.0，FFmpeg 8.1（Homebrew；`h264_videotoolbox` / `hevc_videotoolbox` / `prores_ks` / `libx264` 可用，无 `libopenh264`）。
本工作全部是 CPU 离屏合成，不依赖窗口/锁屏状态（未用 `screencapture`，未测 GPU 上屏）。

## 1. 交付结构

| 模块 | 文件 | 内容 |
| --- | --- | --- |
| 帧 | `crates/editroom-render/src/frame.rs` | `Frame`（BGRA8、straight alpha）、`Rgba`、双线性采样（边缘夹取）、`mean_abs_diff` |
| 混合 | `crates/editroom-render/src/blend.rs` | 原版 18 种 `BlendMode` + Photoshop 非可分离模式 + straight-alpha 合成 |
| 调色 | `crates/editroom-render/src/color.rs` | `GradeParams`、`WheelPoint`、内置 looks（原版 8+1）、`LookMath`（filmPrint/goldenHour/pastel/bleachBypass）、`BakedGrade` 33³ 立方烘焙 |
| LUT | `crates/editroom-render/src/lut.rs` | `.cube` 1D/3D 解析（`LUT_3D_SIZE`/`LUT_1D_SIZE`/`DOMAIN_MIN/MAX`/注释/错误/上限）、trilinear 采样、`apply_frame(strength)` |
| 转场 | `crates/editroom-render/src/transition.rs` | dissolve / wipe（四方向+柔边）/ dip-to-black / fade，`FadeCurve`（linear/easeIn/easeOut/smooth） |
| 取景 | `crates/editroom-render/src/reframe.rs` | `FitMode`（Letterbox/Fill）、`fit_placement`、`ReframeSpec`、9:16/1:1/任意 aspect 输出尺寸、`reframe` |
| 时间映射 | `crates/editroom-render/src/source.rs` | `SpeedRamp`（移植自 `Model/SpeedRamp.swift`）、`SourceClock`（freeze/speed/ramp/镜像倒放） |
| 文字 | `crates/editroom-render/src/text.rs` | `TextSpec`、`ab_glyph` 栅格化、系统字体路径/家族/回退链（含 CJK）、描边、阴影、对齐、tracking |
| 规格 | `crates/editroom-render/src/spec.rs` | `RenderSpec` / `RenderLayer` / `LayerSource` / `TransformSpec` / `TransitionInstance` / `ExportOptions` 等输入结构 |
| 适配 | `crates/editroom-render/src/project.rs` | `render_spec_from_project(&Project)`：现有字段 + `other` 里的原版 JSON（grade/text/transform/blend/transitionIn/freeze/ramp/reversed/curve），复刻原版 `transitionSpan` 规则 |
| 合成 | `crates/editroom-render/src/compositor.rs` | `Compositor` + `FrameProvider`，逐层合成（fit→变换→烘焙调色→fade/转场修饰→blend 叠加） |
| Alpha | `crates/editroom-render/src/alpha.rs` | ProRes 4444 / HEVC alpha 探测与 FFmpeg 子进程解码、HEVC alpha 能力检测与回退记录 |
| 媒体 | `crates/editroom-render/src/media.rs` | `MediaProvider`：普通视频走 `editroom-media::VideoDecoder`，透明 overlay 走 alpha 子进程 |
| 导出 | `crates/editroom-render/src/export.rs` | `export_composed`：逐帧 BGRA → ffmpeg rawvideo 管道编码 mp4/mov，原子临时文件+rename、取消/失败清理、进度回调、编码器选择 |
| 示例 | `crates/editroom-render/examples/render_evidence.rs`、`render_bench.rs` | 证据片导出 + 直接/导出抽帧对比；1080p 合成 benchmark |
| 证据 | `docs/evidence/p2/render/` | 本报告、mp4、ffprobe 文本、两张 PNG、对比/摘要、bench 输出、门禁日志 |

## 2. 功能逐项与对应实现/测试

### 2.1 调色（原版 `Model/ColorGrade.swift`）
- 参数：`GradeParams`（`src/color.rs:49`）：`exposure`（stops）、`contrast`、`saturation`、`temperature`/`tint`（原版 White Balance 即这两项）、`shadows/midtones/highlights` 色轮（`WheelPoint::offset`，`src/color.rs:21`）+ `shadows_level/midtones_level/highlights_level`（`level_offset`，`src/color.rs:42`）、`look`/`look_intensity`、`off`、`look_is_log`。
- 公式：`GradeRecipe::apply`（`src/color.rs:218` 起）与原版顺序一致：曝光增益 → 色温/色调偏移 → luma 权重色轮+lift → 对比度 → fade → 饱和度；look 先作用于像素再按 `look_intensity` 混合，然后套用户配方（`GradeParams::apply_rgb`，`src/color.rs:130`）。
- 内置 looks：`builtin_look_names`（`src/color.rs:305`）：`Warm film`、`Golden hour`、`Film print`、`Teal and orange`、`Pastel`、`Bleach bypass`、`Mono`、`Cool night`、`Faded`；`film_print` 用原版 20 项 `filmPrintSettings`（`src/color.rs:523`），`goldenHour`/`pastel`/`bleachBypass` 按 `LookMath` 移植；名称匹配大小写/标点无关（`filmPrint`/`goldenHour`/`bleachBypass` 也可用，`is_builtin_look`，`src/color.rs:321`）。
- 烘焙：`BakedGrade`（`src/color.rs:542`）把整组调色烘成 33³ LUT，合成器每层烘一次、逐帧单次 trilinear 查询（对应原版 `GradeBaker`/`GradeCube`）；`GradeParams::apply_frame` 保留逐像素直接计算用于 API/测试。
- 测试（`src/color.rs` `mod tests`）：中性/关闭不变、曝光方向（+1 stop 0.4→0.8）、对比度（暗降亮升、0.5 支点不动）、饱和度方向（−100 变灰）、温度/色调通道方向、色轮 RGB 角度与 luma 权重、亮度档位（shadowsLevel 提暗、highlightsLevel 压亮）、全部内置 look 非零改变与别名、look_intensity 混合、`.cube` look + 强度混合、烘焙近似直接计算（<0.01）、重复应用确定性/参数不被修改（撤销无关：`apply_frame` 是 `&self` 纯函数，从 raw 拷贝重算得同一帧）。

### 2.2 LUT（`src/lut.rs`）
- 解析 `CubeLut::parse`/`load`（`src/lut.rs:94`、`254`）：支持 `TITLE`、`LUT_3D_SIZE`、`LUT_1D_SIZE`、`DOMAIN_MIN/DOMAIN_MAX`、`#` 注释、空行、空白分隔、未知关键字跳过；3D 顺序为红最快 `(b*size+g)*size+r`。
- 上限/错误：`MAX_3D_SIZE = 128`（~25 MB f32，`src/lut.rs:25`）、`MAX_1D_SIZE = 65536`（`src/lut.rs:27`）；`LutError`（`src/lut.rs:31`）覆盖缺尺寸、同时给 1D+3D、尺寸越界（<2 或超上限）、行数不符、坏数据行、非法 DOMAIN、IO。
- 采样：`sample`（`src/lut.rs:295`）trilinear（3D）/线性（1D，按通道曲线列）；域外夹取；`apply_frame(frame, strength)`（`src/lut.rs:309`）逐像素混合强度 0..1。
- 测试：identity LUT 任意点还原；已知通道交换 3D LUT；DOMAIN_MIN/MAX 映射与夹取；注释/tab/TITLE；1D identity 与反相；12 种错误分支；`apply_frame` 0.5 强度已知结果、0 强度不变、缺文件报错。

### 2.3 转场与 fade（`src/transition.rs`）
- `FadeCurve`（`src/transition.rs:18`）4 条曲线与原版一致（linear、easeIn=cubic、easeOut、smooth=smoothstep），`from_key` 接受 `easeIn`/`ease_in`/`Ease In` 等。
- `TransitionKind`（`src/transition.rs:67`）：`Dissolve`、`DipToBlack`、`Wipe`；`WipeSpec`（`src/transition.rs:101`）：四方向 + `softness`（帧尺寸比例柔边，`wipe_coverage`，`src/transition.rs:138`）。
- 低层混合：`mix_dissolve`（214）、`mix_wipe`（226）、`mix_dip_to_black`（260，0.5 处黑，前一半 outgoing 按 `1-curve(p)` 淡出、后一半 incoming 按 `curve(p)` 淡入）、`mix_transition`（276）、`fade_from_black`/`fade_to_black`（198/203）。
- 时间线：合成器按 `TransitionInstance { from, to, start, end, spec }` 区间计算进度：dissolve 乘 incoming opacity；wipe 对 incoming 逐像素 coverage；dip-to-black 在 cut（incoming 层 `start`）前淡出 outgoing、cut 后淡入 incoming，cut 处露出下层/黑（`Compositor::render_frame`，`src/compositor.rs:118`；过渡期间图层活动区间扩展 `layer_bounds`，`src/compositor.rs:246`）。
- 原版规则：`project.rs` 的 `transition_span`（`src/project.rs:461`）复刻 `Project.transitionSpan`（`Project.swift:1135–1156`）：先借 incoming head room（`cut-dur..cut`），否则借 outgoing tail room（`cut..cut+dur`），dip 跨 cut 居中 `cut±d/2`，时长受两 clip 时长限制；适配器对无 `curve` 的 wipe 默认 `Smooth`（对应原版 wipe `p·p·(3−2p)`，`src/project.rs:349` 起）。
- 测试：曲线形状/端点/解析；dissolve 0/50/100% 像素 + ease-in 中点偏向 outgoing；wipe 四方向 0/50/100% + 柔边中间覆盖列；dip 0/50/100% 黑 + 1/4 处 linear/easeIn 方向；fade 工具；`interval_progress`；合成器级 dissolve/wipe/dip 时间线 0/50/100% 与 cut 黑（`src/compositor.rs:676`）；alpha 感知合成。

### 2.4 叠加层与画中画（`src/compositor.rs`、`src/blend.rs`、`src/alpha.rs`）
- `TransformSpec`（`src/spec.rs:44`）：`x`/`y`（画布比例偏移，y 向下）、`scale`（相对 fit）、`rotation`（度，顺时针）、`opacity`；`composite_media`（`src/compositor.rs:324`）用逆变换 + 双线性采样（源外透明），按旋转矩形包围盒裁剪。
- 混合：`BlendMode`（`src/blend.rs:10`）覆盖原版 18 种：normal/darken/multiply/colorBurn/linearBurn/lighten/screen/colorDodge/add/overlay/softLight/hardLight/difference/exclusion/hue/saturation/color/luminosity；`composite_pixel`（`src/blend.rs:219`）按 straight alpha 做 `out = base·da·(1−sa) + blend(base,top)·sa`，`opacity` 乘 alpha。
- 画中画：fit 后缩放/平移/旋转的 media 层；solid 层同样走 transform + blend + fade + 转场（evidence 中半透明 rot 12° 的 Screen PiP）。
- 透明 overlay 解码（`src/alpha.rs`）：
  - `probe_alpha`（`src/alpha.rs:77`）用 ffprobe 读 codec/pix_fmt/尺寸/alpha side data；`pix_fmt_has_alpha`（`src/alpha.rs:62`）识别 `yuva*`/RGBA/BGRA/ARGB/gbrap/ya/pal8。
  - `decode_frame_with_alpha`（`src/alpha.rs:209`）用 ffmpeg 子进程 `-pix_fmt rgba` 解一帧，保留真实 alpha。
  - 测试生成 `ffmpeg -f lavfi -i color=c=red@0.5 ... -c:v prores_ks -profile:v 4 -pix_fmt yuva444p10le` 夹具：解码 alpha≈0.5、red overlay；`Frame::composite_over` 与 `Compositor`+`MediaProvider` 两条路径都验证 50% 红盖蓝得紫（`src/alpha.rs` 测试 `prores_4444_alpha_decodes_and_composites_with_real_transparency`、`prores_4444_overlay_composites_through_media_provider_and_compositor`）。
  - HEVC alpha：`hevc_alpha_capability`（`src/alpha.rs:158`）检测 ffmpeg HEVC 解码器是否宣称 alpha（本机 FFmpeg 8.1 原生 `hevc` 不输出 Apple alpha）；`decode_frame_with_alpha` 逐帧实际检查 alpha 通道：若解出 `<255` 则 `alpha_used=true` 并使用；否则记录 `note`（能力原因 + "falling back to opaque"）回退不透明，`MediaProvider::notes()` 暴露（`src/media.rs:48`）。测试 `hevc_alpha_uses_it_when_ffmpeg_decodes_alpha_otherwise_records_opaque_fallback` 用 `hevc_videotoolbox -alpha_quality 0.75` 夹具走两条分支（本机走回退并断言 note 与能力结论一致；若未来解出 alpha 则断言真实透明并参与合成）。
- 备注：`MediaProvider`（`src/media.rs:29`）普通视频复用 `editroom-media::VideoDecoder`（BGRA, seekable）；alpha/HEVC/图片/打不开的文件走 ffmpeg 管道解码并记录 note。

### 2.5 文字/标题（`src/text.rs`）
- `TextSpec`（`src/text.rs:83`）：`text`（支持 `\n`）、`font_name`、可选 `font_path`、`bold`、`size`（相对 1080 px 高的点数，与原版一致）、`color`、`x`/`y`（中心归一化坐标，y 向下）、`align`（Left/Center/Right）、`outline`（颜色+宽度）、`shadow`（颜色/opacity/blur/distance/angle，None=正下方，角度顺时针自正上方）、`tracking`（% 字号）。
- 栅格化：`text_frame`（`src/text.rs:324`）用 `ab_glyph`（`FontVec::try_from_vec_and_index`，TTC face 0）；字体解析顺序：显式 `font_path` → `font_name` 映射（Helvetica/Helvetica Neue/Arial/Arial Unicode/PingFang/Hiragino/Heiti/Songti/DejaVu/Liberation/Noto）→ 系统回退链（macOS/Linux/Windows 路径，`family_paths` `src/text.rs:135`、`fallback_paths` `src/text.rs:191`）；逐字缺字回退（Helvetica 缺中文时由 Arial Unicode/Hiragino/STHeiti 补字，`FontChain::pick`）。
- 绘制：逐字 `outline_glyph().draw()` 写覆盖率 mask；描边=outline_width/2 半径灰度膨胀（`dilate`，`src/text.rs:534`）；阴影=偏移 + 3 遍盒式模糊（`box_blur`，`src/text.rs:588`）先画，再描边，再填充；块以 `(x·W, y·H)` 为中心按对齐放置；超 16384 px 或 64 MP 报错拒绝。
- 缓存：`TextCache`（`src/text.rs:642`）按 spec+画布尺寸哈希，合成器逐帧复用。
- 测试：空文本透明不 panic；ASCII 非空像素+颜色正确；中文/非 ASCII（`"你好，世界！Été 123"`）经回退字体渲染非空像素且不 panic；位置/对齐/字号改变图像且质心方向正确；描边出现描边色+填充色；阴影出现偏移暗像素；超大字号被拒绝。
- Evidence 帧可见 `Editroom · 你好，世界`（白字、黑描边+阴影）。

### 2.6 定格帧 / 变速 / SourceClock（`src/source.rs`）
- `SpeedRamp`（`src/source.rs:13`）逐函数移植 `Model/SpeedRamp.swift`：`speed_at`（log-speed smoothstep）、`extremes`、`span`（分段 + 24 段 Simpson）、`source_from`（正/反向逐步求解 + 40 次二分）、`shifted`、`mirrored`、`drawn`。
- `SourceClock`（`src/source.rs:220`）：`source_time(t)`（`src/source.rs:239`）= freeze 固定 `source_start`；有 ramp 时 `ramp.source_from(source_start, t-start, speed)`；否则线性 `source_start + (t-start)*speed`；`reversed && source_length` 时取 `length - forward`（镜像倒放）。
- `RenderLayer`（`src/spec.rs:72`）带 `speed`/`ramp`/`freeze`/`reversed`/`source_length`；适配器从 `other` 的 `ramp`/`freeze`/`reversed` 解析，`source_length` 取 asset duration（`src/project.rs:94` 起）。
- 测试：常量速度（含 lead-in 负时间）；freeze 任意 t 恒定且忽略 speed/ramp；ramp 速度值/极值/span 快慢方向/`source_from` 往返反演/backwards；时钟按 ramp 走源时间；reversed 镜像与无长度降级；shift/mirror/drawn；合成器测试验证 provider 实际被问到的 source_time（freeze 恒 source_start、speed 2 在 +0.25 s 问 5.5、reversed 问 length−forward）。

### 2.7 reframe / 画幅（`src/reframe.rs`）
- `FitMode`（`src/reframe.rs:9`）：`Letterbox`（原版默认 contain 居中，留黑边）与 `Fill`（cover 居中裁剪）；`fit_placement`（`src/reframe.rs:42`）；`ReframeSpec`（64）+ `reframe`（126）双线性重采样；`size_for_aspect`（88）从源尺寸按 `"9:16"`/`"1:1"`/`"16:9"`/任意 `"w:h"` 得偶数输出尺寸（短边保持：1920×1080 → 9:16 得 1080×1920、1:1 得 1080×1080、4:5 得 1080×1350、21:9 得 2520×1080）；`parse_aspect`（105）。
- 合成器的每层 fit：`RenderSpec.fit` 默认 `Letterbox`，`RenderLayer.fit` 可覆盖；输出尺寸就是 `RenderSpec.width/height`（竖屏/方形由调用方按 `size_for_aspect` 给出）。
- 测试：aspect 解析/尺寸各例；64×16 红图 letterbox 到 32×32（上下黑条、中间红）与 fill（铺满裁切）；半宽源 fill 居中裁剪到蓝中心；160×90 teal 到 9:16 / 1:1 / 4:5 的 letterbox/fill 像素与输出尺寸；同尺寸 near-identical；`fit_placement` 数值。

### 2.8 合成导出（`src/export.rs`）
- `export_composed`（`src/export.rs:203`）：`Compositor` 按 `frame_time(i, fps) = i/fps + 1e-4`（`src/export.rs:39`，对应原版 `compositionTime + 1e-4`）逐帧合成 BGRA → 写 ffmpeg 子进程 stdin（`-f rawvideo -pix_fmt bgra -s WxH -r fps -i -`）→ H.264 mp4/mov（`-an`，无音轨；音频由 audio-parity 合并）。
- 编码器选择：`select_encoder`（`src/export.rs:98`）按 `h264_videotoolbox` → `libopenh264` → `libx264` 偏好（与 `crates/editroom-export/src/plan.rs:537–563` 同序；libx264 仅在 ffmpeg 子进程存在且无其他时兜底）；可显式指定 `ExportOptions.encoder`；本机证据实际使用 `h264_videotoolbox`（`-q:v 65 -pix_fmt yuv420p`）。`fps_arg` 保留 30000/1001、24000/1001 等分数率。
- 原子/清理/取消/进度：输出写目标目录内独特临时文件（`.{stem}.{pid}.{n}.tmp.{ext}`，`temp_output_path`，`src/export.rs:174`）成功后 `rename`；`TempGuard`（`src/export.rs:153`）失败/取消时删临时文件；`kill_and_reap` 杀并回收子进程；stderr 独立线程排空；每帧前检查 `AtomicBool` 取消；`on_progress` 每帧回调 `ExportProgress{frame,total_frames,time}`；返回 `ExportReport`（output/frames/duration/fps/width/height/encoder/bytes/elapsed_ms）。`compare_exported_frame`（`src/export.rs:350`）抽导出帧与直接合成帧计算平均绝对差。
- 测试（`src/export.rs`）：编码器选择偏好/显式/报错；真实导出 mp4：5 帧、原子无残留临时文件、ffprobe 回读 h264 64×48、进度 5 次、取消前置/中途取消无产物无残留；导出抽帧 vs 直接合成平均差 <10；缺 ffmpeg 报 `Export` 错误。

### 2.9 适配与 API
- `render_spec_from_project(&Project)`（`src/project.rs:30`）：读取现有字段（`width/height/fps`、`video_tracks` hidden、clip `start/duration/source_start/speed/fade_in/fade_out`、`asset.url()/duration`、`color`、`kind`）并从 `other` 容错解析原版 JSON（`grade`/`text`/`transform`/`blend`/`transitionIn`/`freeze`/`ramp`/`reversed`/`fadeInCurve`/`fadeOutCurve`），不依赖未合入的新模型字段；新模型合并后 core 的 `render_plan` 直接构造 `RenderSpec` 即可。
- 测试（`src/project.rs`）：尺寸/fps/层排序/solid 颜色；grade/transform/blend/ramp/freeze/reversed/曲线解析；TextStyle+描边+阴影解析；dissolve head-room / dip 跨 cut / wipe 方向柔边 + 默认 smoothstep；隐藏轨/音频跳过/坏 transition kind 报错；原版 JSON 文档 round-trip 保留 `other`。

## 3. 复用检索与依赖（写前检索结论）

| 候选既有实现 | 位置 | 结论 |
| --- | --- | --- |
| ffmpeg 定位 | `crates/editroom-export/src/ffmpeg.rs:58` `locate_ffmpeg` | **复用**：`media.rs`、`export.rs`、示例直接调用 `editroom_export::locate_ffmpeg()` |
| ffprobe 封装 | `crates/editroom-export/src/ffmpeg.rs:98` `ffprobe` | 导出测试复用 `editroom_export::ffprobe` 回读；`alpha.rs` 需要 `pix_fmt`/side_data（`StreamSummary` 未含），自行调 ffprobe JSON |
| 编码器选择 | `crates/editroom-export/src/plan.rs:537–563`（私有） | **未直接复用**（`encoders`/分支私有，且不改其他 crate 源码）；在 `export.rs:98` 复刻同序。移除条件：把共享 `select_encoder` 提到 `editroom-export` 公共 API 后改调它 |
| 视频解码 | `crates/editroom-media/src/video.rs:36` `VideoDecoder`（`frame_at` + `BgraFrame`） | **复用**：`MediaProvider` 普通视频层直接使用；alpha/HEVC/图片层因 `VideoDecoder` 无 alpha 能力查询/回退记录，改走 `alpha.rs` ffmpeg 子进程管道 |
| 项目模型 | `crates/editroom-project/src/model.rs` `Project`/`Clip`/`MediaAsset`、`project.rs`、`query.rs` | **复用**：`render_spec_from_project` 只读现有公开字段 + `clip.other`；不新增字段依赖 |
| 数值/曲线 | 原版 Swift（只读参照） | 纯公式移植，无 Rust 既有等价实现；无文件级近似重复（`dup-ledger` 通过） |
| 帧类型 | `crates/editroom-media/src/frame.rs` `BgraFrame` | 该类型带 `pts`、无 buffer 变换/采样/混合能力，合成器内部用自有 `Frame`（同 BGRA8 布局，边界转换零拷贝 `from_bgra`） |

新增外部依赖（精确版本，`Cargo.lock` 固定）：
- `ab_glyph = "=0.2.32"` — Apache-2.0，纯 Rust、零 unsafe，维护活跃；文本栅格化（`OutlineGlyph::draw`）。传递：`ab_glyph_rasterizer 0.1.10`（Apache-2.0）、`owned_ttf_parser 0.25.1`、`ttf-parser 0.25.1`。
- **lock 钉定 `owned_ttf_parser 0.25.1`**：默认解析到的 0.25.3 把 `PreParsedSubtables.face` 改成私有导致 `ab_glyph 0.2.32` 编译失败（E0616）；执行 `cargo update -p owned_ttf_parser --precise 0.25.1 --offline` 并入库 `Cargo.lock`（cargo 提示该版本已 yanked）。移除条件：`ab_glyph` 发布兼容 0.25.3+ 后升级并去掉锁钉。
- 其余（`editroom-project`/`editroom-export`/`editroom-media`、`serde = 1.0.230`、`serde_json = 1.0.157`）均为 workspace 既有依赖/固定版本。
- 无 unsafe（`#![forbid(unsafe_code)]`）；不链接 FFmpeg/GPL：编码与 alpha 解码只通过 `ffmpeg`/`ffprobe` 子进程；`prores_ks` 只在测试里生成夹具数据。

## 4. 证据（`docs/evidence/p2/render/`）

文件与生成命令：
- `composed_export.mp4`、`warm_print.cube`、`ffprobe.txt`、`frame_direct_1.10s.png`、`frame_export_1.10s.png`、`compare.txt`、`summary.txt`：
  ```
  CARGO_TARGET_DIR=... cargo run -p editroom-render --example render_evidence -- --media-dir .media --out-dir docs/evidence/p2/render
  ```
  场景：640×360@30 fps、2.4 s（72 帧）。轨道 0：`clip-a.mp4`（0–1.4 s，`source_start 0.5`，`grade.look = warm_print.cube` + 曝光/对比/饱和/温度/色轮/亮度档位）在 0.8–1.4 s Smooth dissolve 到 `clip-b.mp4`（1.4–2.4 s，`source_start 1.0`，look `Golden hour`）。轨道 1：半透明 solid PiP（`Rgba(1,0.55,0.15,0.85)`，scale 0.42，x 0.30，y −0.30，rotation 12°，`Screen` blend，opacity 0.75，EaseOut/Smooth fade）。轨道 2：文字 `Editroom · 你好，世界`（Helvetica 粗体 + CJK 回退，size 76，白色，8 px 黑色描边，黑阴影 12 blur/6 distance，tracking 2，Smooth fade）。
- `ffprobe.txt`：`ffprobe -v error -show_format -show_streams -count_frames composed_export.mp4` 原样输出（h264 High，640×360，yuv420p，30/1 fps，nb_frames=72，nb_read_frames=72，duration 2.400000，bit_rate 353270，bytes 107116）。
- 抽帧对比（`compare.txt`）：第 33 帧（PTS 1.10 s，dissolve 中点）直接合成帧 vs 导出 mp4 抽取帧：
  - 平均每通道绝对差 **1.8202 / 255**（阈值 12.0，PASS）；
  - 采样点（BGRA）：(160,100) direct [181,121,229,255] → exported [183,120,231,255]；(320,180) [79,188,214,255] → [79,187,215,255]；(480,90) [51,137,244,255] → [50,138,247,255]；(300,320) [240,89,163,255] → [241,86,166,255]。
  - PNG 两张 640×360，肉眼可见 dissolve 混合、旋转 Screen PiP 块与带描边/阴影的中英文标题。
- 导出报告（`summary.txt`）：encoder `h264_videotoolbox`，72 帧，2.400 s，107116 bytes，export_ms 9554.2（同机有并行构建，非纯基准口径），media_notes 无回退。
- 性能 benchmark：见 §4.1。

### 4.1 性能数字（1080p 合成）

- 命令（release 二进制，已用最终源码构建）：
  ```
  /usr/bin/time -l /Volumes/DataExt/tmp/cargo-targets/video-render-76d8fefd/release/examples/render_bench 30
  ```
  原始输出在 `bench.txt`（含口径/机器/命令/load）。机器 Apple M4（10 核，16 GB），macOS 27.2.1，Rust 1.100.0，release（opt-level 3）单线程；口径仅 `render_frame`，内存 provider 每次 clone 缓存的 1920×1080 BGRA 源帧，不含文件解码、音频、H.264 编码与上屏；每 case 先 5 帧 warm-up 不计入，测 30 帧。测量时同机有其他会话在编译（load average 46.85），因此 wall time 受核争用放大约 2×（同一进程 `/usr/bin/time -l`：real 14.61 s，user 6.12 s，sys 0.19 s，60 帧计时 + 10 帧 warm-up + 建表/造帧；折算每计时帧用户态约 ~90–100 ms）。
  - `single_1080p_graded`（整幅 1080p + Film print look + 曝光/对比/饱和/温色/色轮/亮度档位烘焙 33³，满帧直路径）：mean **172.55 ms**，median 175.97 ms，p95 235.00 ms，min 118.96 ms，max 274.94 ms，effective 5.8 fps（wall，含负载争用）；未烘焙前的同机粗测约 500–700 ms/帧，故 33³ 烘焙 + 满帧直路径约 3× 提速。
  - `three_layer_graded_pip_text`（上述调色底 + 旋转 12° / scale 0.36 / Screen blend / opacity 0.85 的 PiP 层 + 带描边/阴影的 1080p 文字层，文字只栅格化一次）：mean **207.79 ms**，median 205.65 ms，p95 310.80 ms，min 142.96 ms，max 320.87 ms，effective 4.8 fps（wall，含负载争用）。
  - 结论：Apple M4 单线程 CPU 实现（纯 Rust、无 SIMD/无并行）1080p 调色满帧约 6 fps、三层合成约 5 fps（受测时机器高负载下的 wall time；CPU 时间约 100 ms/帧量级），足以离线导出与测试，不作为实时预览路径（P2 预览按 `docs/ARCHITECTURE.md` §3.2 走 GPU/原生视图）。

## 5. 红→绿与门禁

- 首次构建：`Cargo.lock` 默认解析 `owned_ttf_parser 0.25.3` 导致 `ab_glyph 0.2.32` E0616 编译失败 → lock 钉 0.25.1 后通过。
- 首次 `cargo test -p editroom-render`：75 passed / 9 failed，失败根因与修复：
  1. `composite_full`/`mix_wipe` 用 `Rgba::scaled` 预缩 RGB 又传 alpha，导致 dissolve/wipe 双重乘 alpha（50% 变 25% 蓝）→ 改为直接用 `composite_pixel(..., opacity)`；`mix_dip_to_black` 前半段改为 `1 - curve(p)` 使 ease-in 保持更亮；
  2. `sample_bilinear` 源边界外按透明权重导致放大/裁剪边缘半透明（fill 顶行变 0.75 红）→ 改为边缘夹取（swscale edge extension 行为）；
  3. reframe 输出尺寸规则改为短边保持（9:16→1080×1920 等）并修正断言；
  4. LUT domain 测试夹具输出应为 0/1 而非 0/0.5；
  5. 对比度中点断言被 8-bit 量化 0.502 击穿 → 容差 0.005；
  6. alpha 测试并行共享临时目录互相 `remove_dir_all` → 每测试独立子目录。
- 首次 `cargo clippy -p editroom-render --all-targets -D warnings`：25(+test) 个 lint（ChunksExact→as_chunks、collapsible-if、derivable Default、negated comparison、large enum variant Box<VideoDecoder>、unused mut 等）→ 全部修复后 0。
- 性能修正：首批 evidence 试跑（未烘焙 look 逐像素算 filmPrint）每帧约 5 s CPU（640×360 输出/720p+1080p 源）；改为原版式 33³ `BakedGrade` 后 72 帧导出（含解码与编码）9554 ms（并行构建负载下），release benchmark 见 §4.1。

最终门禁（均在本 worktree 最终源码上运行，日志在 `docs/evidence/p2/render/gates/`；`test`/`smoke` 复用主仓库已建好的 debug target dir 以节省编译，`clippy`/`fmt` 在 worktree target dir 增量完成；全部 `-j 2`）：

| 门禁 | 命令 | 退出码 | 备注 / 日志 |
| --- | --- | --- | --- |
| fmt | `cargo fmt --all -- --check` | 0 | `gates/fmt.log`（空输出即无差异） |
| clippy | `cargo clippy --workspace --all-targets -j 2 -- -D warnings` | 0 | `gates/clippy.log`（最终增量运行；首次全量工作区 clippy 亦为 0，14m56s） |
| test | `cargo test --workspace -j 2` | 0 | `gates/test.log`（所有 crate 测试 + doctest 通过；editroom-render 85 tests + 1 doctest） |
| smoke | `CARGO_JOBS=2 scripts/smoke.sh` | 0 | `gates/smoke.log`：`captured 2940x1846 px, 202542 colours` → `SMOKE OK` |
| api-snapshot | `scripts/api-snapshot.sh --check` | 0 | `gates/api-snapshot.log`（`docs/api/PUBLIC-API.md` 已重新生成并入库） |
| dup-ledger | `python3 scripts/dup-ledger.py --check` | 0 | `gates/dup-ledger.log`（1 既有 ledger 行有效，无未登记重复） |
| dup-selftest | `python3 scripts/dup-ledger.py --selftest` | 0 | `gates/dup-selftest.log`（selftest ok） |

`gates/summary.txt` 记录日期、HEAD 与每条命令的退出码。

## 6. 未验证项与剩余风险

1. **HEVC alpha**：本机 FFmpeg 8.1 原生 `hevc` 解码器对 `hevc_videotoolbox -alpha_quality` 生成的 hvc1 alpha 片解出全不透明（测试证实并走回退 note）；是否有任何 FFmpeg 版本/解码器能解 Apple HEVC alpha 未验证（代码按实际解码出的 alpha 决定：一旦解出即使用）。
2. **1D `.cube`**：按每行 RGB 为三条通道响应曲线实现（通道独立查表），仅有合成 identity/invert 测试；未用 DaVinci/Adobe 真实 1D `.cube` 交叉验证。
3. **文字**：逐字排布（无 HarfBuzz shaping），不支持连字/阿拉伯文/印度文复杂脚本与 bidi；TTC 只取 face 0；粗体优先映射系统 bold 文件、否则覆盖率膨胀近似；字体家族映射是硬编码路径表，仅 macOS 路径在本机验证（Linux Noto/WenQuanYi、Windows Arial/YaHei 路径只写未运行）。中文渲染测试在本机 macOS（Arial Unicode/Hiragino/STHeiti 回退）通过。
4. **HDR / Log**：未移植 `SourceColor`（HLG/PQ/Apple Log → Rec.709）；`RenderSpec` 按 SDR Rec.709 处理，`project.hdr == Some(true)` 未处理（适配器不报错、按 SDR 合成）。`look_is_log` 仅保留字段。
5. **效果扩展**：ClipEffects 的 mask / green screen / film grain / 剪贴 drop shadow / Hue-Saturation / Levels / 音频 crossfade 未实现（超出本任务清单，留待后续）；`docs/FULL-PARITY.md` 勾选未改（不在本分支 ownership，由 Leader 回填）。
6. **编码器分支**：本机无 `libopenh264`，其参数分支未实跑，仅代码路径；`libx264` 是 ffmpeg 二进制可选的 GPL 编码器，仅在 `h264_videotoolbox` 与 `libopenh264` 都缺失时最后兜底（与 editroom-export 现状一致），本机导出实测用 `h264_videotoolbox`；导出交叉验证只对同机 ffmpeg 抽取帧，未测跨播放器色彩管理差异。
7. **导出格式/平台**：mp4 实测；mov 容器分支只改了临时后缀/扩展名，未单独出证据；Windows `rename` 覆盖已存在目标的行为未验证（Unix 原子替换已测）；取消延迟为每帧检查（帧内不可中断）。
8. **性能口径**：benchmark 只量 `render_frame`（内存 provider 每次 clone 缓存源帧，含 clone/分配），不含文件解码、H.264 编码、音频、上屏；只测 Apple M4 release 单线程；未测 4K/多线程/长时间内存。
9. **适配器**：只读现有 `Project` 字段与 `other` 中已知 JSON 键；未来新模型字段若改名需同步 `project.rs`；`render_spec_from_project` 不检查媒体文件是否存在（由 `MediaProvider`/导出阶段处理并记 note/报错）。
10. `warm_print.cube` 证据 LUT 为示例脚本确定性生成的 17³ 表，验证 LUT 应用链路而非特定胶片 LUT 的美术效果。
11. **倒放**：`SourceClock` 的镜像时间映射已实现并测试（`reversed + source_length`）；未实现原版 `Reverser` 的逆向帧内存缓冲，倒放导出依赖 `editroom-media::VideoDecoder::frame_at` 的向后 seek（功能可用但逐帧 seek 较慢，未做性能/长片测量）。
