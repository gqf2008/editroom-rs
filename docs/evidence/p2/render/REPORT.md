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
- 解析 `CubeLut::parse`/`load`（`src/lut.rs:108`、`268`）：支持 `TITLE`、`LUT_3D_SIZE`、`LUT_1D_SIZE`、`DOMAIN_MIN/DOMAIN_MAX`、`#` 注释、空行、空白分隔、未知关键字跳过；3D 顺序为红最快 `(b*size+g)*size+r`。
- 上限/错误：`MAX_3D_SIZE = 128`（~25 MB f32；原版允许 256³≈200 MB，128 限制最坏分配并覆盖实用 LUT）、`MAX_1D_SIZE = 65536`（`src/lut.rs:31`）、文件大小 `MAX_CUBE_BYTES = 64 MiB`（先 metadata/`take` 检查，`LutError::TooLarge`）；`LutError` 覆盖缺尺寸、同时给 1D+3D、尺寸越界（<2 或超上限）、行数不符、坏数据行、非法 DOMAIN、TooLarge、IO。
- 采样：`sample`（`src/lut.rs:327`）trilinear（3D）/线性（1D，按通道曲线列）；域外夹取；`apply_frame(frame, strength)`（`src/lut.rs:341`）逐像素混合强度 0..1。
- 测试：identity LUT 任意点还原；已知通道交换 3D LUT；DOMAIN_MIN/MAX 映射与夹取；注释/tab/TITLE；1D identity 与反相；12 种错误分支；`apply_frame` 0.5 强度已知结果、0 强度不变、缺文件报错。

### 2.3 转场与 fade（`src/transition.rs`）
- `FadeCurve`（`src/transition.rs:18`）4 条曲线与原版一致（linear、easeIn=cubic、easeOut、smooth=smoothstep），`from_key` 接受 `easeIn`/`ease_in`/`Ease In` 等。
- `TransitionKind`（`src/transition.rs:67`）：`Dissolve`、`DipToBlack`、`Wipe`；`WipeSpec`（`src/transition.rs:101`）：四方向 + `softness`（帧尺寸比例柔边，`wipe_coverage`，`src/transition.rs:138`）。
- 低层混合：`mix_dissolve`（214）、`mix_wipe`（226）、`mix_dip_to_black`（260，0.5 处黑，前一半 outgoing 按 `1-curve(p)` 淡出、后一半 incoming 按 `curve(p)` 淡入）、`mix_transition`（276）、`fade_from_black`/`fade_to_black`（198/203）。
- 时间线：合成器按 `TransitionInstance { from, to, start, end, spec }` 区间计算进度：dissolve 乘 incoming opacity；wipe 对 incoming 逐像素 coverage；dip-to-black 在 cut（incoming 层 `start`）前淡出 outgoing、cut 后淡入 incoming，cut 处露出下层/黑（`Compositor::render_frame`，`src/compositor.rs:136`；过渡期间图层活动区间扩展 `layer_bounds`，`src/compositor.rs:264`）。
- fade：clip 自身 fade_in/fade_out 用 **min**（同原版 `RenderLayer.opacity`/`Clip.fadeGain`，不是乘积），并按原版 `Clip.clampFades` 先夹 `fade_in<=duration`、`fade_out<=duration-fade_in`；合成器对直接构造的 `RenderSpec` 也做同样夹取；adapter 同步夹取。
- 原版规则：`project.rs` 的 `transition_span`（`src/project.rs:483`）复刻 `Project.transitionSpan`（`Project.swift:1135–1156`）：先借 incoming head room（`cut-dur..cut`），否则借 outgoing tail room（`cut..cut+dur`），dip 跨 cut 居中 `cut±d/2`，时长受两 clip 时长限制；适配器对无 `curve` 的 wipe 默认 `Smooth`（对应原版 wipe `p·p·(3−2p)`，`src/project.rs:371` 起）。
- 测试：曲线形状/端点/解析；dissolve 0/50/100% 像素 + ease-in 中点偏向 outgoing；wipe 四方向 0/50/100% + 柔边中间覆盖列；dip 0/50/100% 黑 + 1/4 处 linear/easeIn 方向；fade 工具；`interval_progress`；合成器级 dissolve/wipe/dip 时间线 0/50/100% 与 cut 黑（`src/compositor.rs:761`）；alpha 感知合成。

### 2.4 叠加层与画中画（`src/compositor.rs`、`src/blend.rs`、`src/alpha.rs`）
- `TransformSpec`（`src/spec.rs:45`）：`x`/`y`（画布比例偏移，y 向下）、`scale`（相对 fit）、`rotation`（度，顺时针）、`opacity`；`composite_media`（`src/compositor.rs:408`）用逆变换 + 双线性采样（源外透明），按旋转矩形包围盒裁剪。
- 混合：`BlendMode`（`src/blend.rs:10`）覆盖原版 18 种：normal/darken/multiply/colorBurn/linearBurn/lighten/screen/colorDodge/add/overlay/softLight/hardLight/difference/exclusion/hue/saturation/color/luminosity；`composite_pixel`（`src/blend.rs:219`）按 straight alpha 做 `out = base·da·(1−sa) + blend(base,top)·sa`，`opacity` 乘 alpha。
- 画中画：fit 后缩放/平移/旋转的 media 层；solid 层走同一套 transform→逆映射/双线性路径（原版 `TimelineCompositor.swift:347-354` 把纯色源裁到画布后应用同一 transform），但 **solid 不调色**（原版 `CompositionBuilder.swift:212` 的 effects 不含 title/solid；合成器只对 media 层加载/烘焙 grade）。evidence 中的半透明 solid PiP 实际是旋转 12°、scale 0.42、偏移 (0.30, −0.30) 的矩形块（重出的 `frame_direct_1.10s.png` 可见斜边），不是整幅洗色。
- 透明 overlay 解码（`src/alpha.rs`）：
  - `probe_alpha`（`src/alpha.rs:77`）用 ffprobe 读 codec/pix_fmt/尺寸/alpha side data；`pix_fmt_has_alpha`（`src/alpha.rs:62`）识别 `yuva*`/RGBA/BGRA/ARGB/gbrap/ya/pal8。
  - `decode_frame_with_alpha`（`src/alpha.rs:213`）用 ffmpeg 子进程 `-pix_fmt rgba` 解一帧，保留真实 alpha。
  - 测试生成 `ffmpeg -f lavfi -i color=c=red@0.5 ... -c:v prores_ks -profile:v 4 -pix_fmt yuva444p10le` 夹具：解码 alpha≈0.5、red overlay；`Frame::composite_over` 与 `Compositor`+`MediaProvider` 两条路径都验证 50% 红盖蓝得紫（`src/alpha.rs` 测试 `prores_4444_alpha_decodes_and_composites_with_real_transparency`、`prores_4444_overlay_composites_through_media_provider_and_compositor`）。
  - HEVC alpha：`hevc_alpha_capability`（`src/alpha.rs:162`）检测 ffmpeg HEVC 解码器是否宣称 alpha（本机 FFmpeg 8.1 原生 `hevc` 不输出 Apple alpha）；`decode_frame_with_alpha` 逐帧实际检查 alpha 通道：若解出 `<255` 则 `alpha_used=true` 并使用；否则记录 `note`（能力原因 + "falling back to opaque"）回退不透明，`MediaProvider::notes()` 暴露（`src/media.rs:63`）。测试 `hevc_alpha_uses_it_when_ffmpeg_decodes_alpha_otherwise_records_opaque_fallback` 用 `hevc_videotoolbox -alpha_quality 0.75` 夹具走两条分支（本机走回退并断言 note 与能力结论一致；若未来解出 alpha 则断言真实透明并参与合成）。
- 备注：`MediaProvider`（`src/media.rs`）普通视频复用 `editroom-media::VideoDecoder`（BGRA, seekable）；alpha 像素格式（ProRes 4444 等 `yuva*`/RGBA/BGRA…）与 HEVC 流走 ffmpeg 管道解码并记录 note；`ffprobe` 流探测与 HEVC `-decoders` 能力查询按层缓存一次（不再逐帧跑），但逐帧 alpha 解码仍是每帧一个 ffmpeg 子进程（未实现常驻解码器，见风险）。notes 去重并封顶 32 条（超出写一条截断说明）；空 path 记 note 并跳过。图片文件未做专门测试（jpg/yuv 会先试 `VideoDecoder`，打不开则回退 ffmpeg pipe；风险见 §6）。

### 2.5 文字/标题（`src/text.rs`）
- `TextSpec`（`src/text.rs:83`）：`text`（支持 `\n`）、`font_name`、可选 `font_path`、`bold`、`size`（相对 1080 px 高的点数，与原版一致）、`color`、`x`/`y`（中心归一化坐标，y 向下）、`align`（Left/Center/Right）、`outline`（颜色+宽度）、`shadow`（颜色/opacity/blur/distance/angle，None=正下方，角度顺时针自正上方）、`tracking`（% 字号）。
- 栅格化：`text_frame`（`src/text.rs:344`）用 `ab_glyph`（`FontVec::try_from_vec_and_index`，TTC face 0）；字体解析顺序：显式 `font_path` → `font_name` 映射（Helvetica/Helvetica Neue/Arial/Arial Unicode/PingFang/Hiragino/Heiti/Songti/DejaVu/Liberation/Noto）→ 系统回退链（macOS/Linux/Windows 路径，`family_paths` `src/text.rs:135`、`fallback_paths` `src/text.rs:191`）；逐字缺字回退（Helvetica 缺中文时由 Arial Unicode/Hiragino/STHeiti 补字，`FontChain::pick`）。
- 绘制：逐字 `outline_glyph().draw()` 写覆盖率 mask；描边=**outline_width 半径**灰度膨胀（`dilate`，原版 `CompositionBuilder.swift:679` 线宽 `200·outlineW/pt` 即外露 `outlineW`，pad 也按 outlineW）；阴影=偏移 + 3 遍盒式模糊先画，再描边，再填充；块以 `(x·W, y·H)` 为中心按对齐放置；超 16384 px 或 64 MP 报错拒绝。合成加粗（`bold_radius`）只在解析出的主字体本身不是粗体（文件名不含 bold/demi/heavy/black/medium）时启用，已选到 Arial Bold 等粗体面时不再二次膨胀。
- 缓存：`TextCache`（`src/text.rs:671`）按 spec+画布尺寸哈希，合成器逐帧复用。
- 测试：空文本透明不 panic；ASCII 非空像素+颜色正确；中文/非 ASCII（`"你好，世界！Été 123"`）经回退字体渲染非空像素且不 panic；位置/对齐/字号改变图像且质心方向正确；描边出现描边色+填充色；描边宽度回归测试验证四边各外扩约 12 px（outline width 12，k=1）；粗体面回归测试验证 bold=true 不改变已选粗体面的渲染；阴影偏移暗像素；超大字号被拒绝。字体/ffmpeg/CJK 字体缺失时测试直接失败（`require_font`/`require_ffmpeg`/`cjk_font_present` 在门禁机上断言存在），不再静默 ok。
- Evidence 帧可见 `Editroom · 你好，世界`（白字、黑描边+阴影）。

### 2.6 定格帧 / 变速 / SourceClock（`src/source.rs`）
- `SpeedRamp`（`src/source.rs:13`）逐函数移植 `Model/SpeedRamp.swift`：`speed_at`（log-speed smoothstep）、`extremes`、`span`（分段 + 24 段 Simpson）、`source_from`（正/反向逐步求解 + 40 次二分）、`shifted`、`mirrored`、`drawn`。
- `SourceClock`（`src/source.rs:220`）：`source_time(t)`（`src/source.rs:239`）= freeze 固定 `source_start`；有 ramp 时 `ramp.source_from(source_start, t-start, speed)`；否则线性 `source_start + (t-start)*speed`；`reversed && source_length` 时取 `length - forward`（镜像倒放）。
- `RenderLayer`（`src/spec.rs:73`）带 `speed`/`ramp`/`freeze`/`reversed`/`source_length`；适配器从 `other` 的 `ramp`/`freeze`/`reversed` 解析，`source_length` 取 asset duration（`src/project.rs:97` 起）。
- 测试：常量速度（含 lead-in 负时间）；freeze 任意 t 恒定且忽略 speed/ramp；ramp 速度值/极值/span 快慢方向/`source_from` 往返反演/backwards；时钟按 ramp 走源时间；reversed 镜像与无长度降级；shift/mirror/drawn；合成器测试验证 provider 实际被问到的 source_time（freeze 恒 source_start、speed 2 在 +0.25 s 问 5.5、reversed 问 length−forward）。

### 2.7 reframe / 画幅（`src/reframe.rs`）
- `FitMode`（`src/reframe.rs:9`）：`Letterbox`（原版默认 contain 居中，留黑边）与 `Fill`（cover 居中裁剪）；`fit_placement`（`src/reframe.rs:42`）；`ReframeSpec`（64）+ `reframe`（126）双线性重采样；`size_for_aspect`（88）从源尺寸按 `"9:16"`/`"1:1"`/`"16:9"`/任意 `"w:h"` 得偶数输出尺寸（短边保持：1920×1080 → 9:16 得 1080×1920、1:1 得 1080×1080、4:5 得 1080×1350、21:9 得 2520×1080）；`parse_aspect`（105）。
- 合成器的每层 fit：`RenderSpec.fit` 默认 `Letterbox`，`RenderLayer.fit` 可覆盖；输出尺寸就是 `RenderSpec.width/height`（竖屏/方形由调用方按 `size_for_aspect` 给出）。
- 测试：aspect 解析/尺寸各例；64×16 红图 letterbox 到 32×32（上下黑条、中间红）与 fill（铺满裁切）；半宽源 fill 居中裁剪到蓝中心；160×90 teal 到 9:16 / 1:1 / 4:5 的 letterbox/fill 像素与输出尺寸；同尺寸 near-identical；`fit_placement` 数值。

### 2.8 合成导出（`src/export.rs`）
- `export_composed`（`src/export.rs:330`）：`Compositor` 按 `frame_time(i, fps) = i/fps + 1e-4`（`src/export.rs:49`，对应原版 `compositionTime + 1e-4`）逐帧合成 BGRA → 写 ffmpeg 子进程 stdin（`-f rawvideo -pix_fmt bgra -s WxH -r fps -i -`）→ H.264 mp4/mov（`-an`，无音轨；音频由 audio-parity 合并）。
- 编码器选择：`select_encoder`（`src/export.rs`）按 `h264_videotoolbox` → `libopenh264` → `libx264` 偏好；其中 `editroom-export` 的私有逻辑（`crates/editroom-export/src/plan.rs:537–563`）是 `h264_videotoolbox` → `libx264`（没有 libopenh264），本 crate 在 GPL 的 libx264 之前插入 LGPL 的 libopenh264，并非同序。可显式指定 `ExportOptions.encoder`；本机证据实际使用 `h264_videotoolbox`（`-q:v 65 -pix_fmt yuv420p`）。`fps_arg` 保留 30000/1001、24000/1001 等分数率；`available_encoders` 的 `-encoders` 查询有 10s 超时并 kill+reap。`ExportOptions` 默认拒绝覆盖已存在目标（`overwrite=false`），拒绝 output 等于输入素材路径或 `protected_paths`（如工程文件）；空时间线（`total_frames()==0`）直接报错不导 1 帧。`ChildGuard` 在错误/取消/`on_progress` panic 时都 kill+reap ffmpeg，`TempGuard` 清临时文件。
- 原子/清理/取消/进度：输出写目标目录内独特临时文件（`.{stem}.{pid}.{n}.tmp.{ext}`，`temp_output_path`，`src/export.rs:288`）成功后 `rename`；`TempGuard`（`src/export.rs:233`）失败/取消时删临时文件；`kill_and_reap` 杀并回收子进程；stderr 独立线程排空；每帧前检查 `AtomicBool` 取消；`on_progress` 每帧回调 `ExportProgress{frame,total_frames,time}`；返回 `ExportReport`（output/frames/duration/fps/width/height/encoder/bytes/elapsed_ms）。`compare_exported_frame`（`src/export.rs:515`）抽导出帧与直接合成帧计算平均绝对差。
- 测试（`src/export.rs`）：编码器选择偏好/显式/报错 + `-encoders` 超时测试；真实导出 mp4：5 帧、原子无残留、ffprobe 回读 h264 64×48、进度 5 次、取消前置/中途取消无产物无残留；已存在目标拒绝/覆盖确认；输出等于输入素材或受保护工程文件被拒绝；空时间线被拒绝；进度回调 panic 后清理临时文件并回收子进程；导出抽帧 vs 直接合成（solid scale 0.5 真实像素断言：中心红、角蓝、边界内外）平均差 <10；缺 ffmpeg 报 `Export` 错误。

### 2.9 适配与 API
- `render_spec_from_project(&Project)`（`src/project.rs:32`）：读取现有字段（`width/height/fps`、`video_tracks` hidden、clip `start/duration/source_start/speed/fade_in/fade_out`、`asset.url()/duration`、`color`、`kind`）并从 `other` 容错解析原版 JSON（`grade`/`text`/`transform`/`blend`/`transitionIn`/`freeze`/`ramp`/`reversed`/`fadeInCurve`/`fadeOutCurve`），不依赖未合入的新模型字段；新模型合并后 core 的 `render_plan` 直接构造 `RenderSpec` 即可。
- 测试（`src/project.rs`）：尺寸/fps/层排序/solid 颜色；grade/transform/blend/ramp/freeze/reversed/曲线解析；TextStyle+描边+阴影解析（title 的 blend/transform 被忽略）；dissolve head-room / dip 跨 cut / wipe 方向柔边 + 默认 smoothstep；隐藏轨/音频跳过/坏 transition kind 报错；fade 按 clampFades 夹取；超大工程尺寸/非有限 clip 时间被拒绝；原版 JSON 文档 round-trip 保留 `other`。
- 尺寸/时间校验：`validate_render_spec`（`src/spec.rs`）被 `Compositor::new` 和 `render_spec_from_project` 共同调用：输出尺寸必须满足 `checked_bgra_len`（`<=16384 px` 且 `<=64 MP`），fps/start/duration/fade/transform/ramp/transition 必须有限，`layer.duration>=0`、`end>=start`、`fade>=0`、transition `start<=end`，title 字号等文本布局值有限。`Frame::from_bgra`/`try_filled`/`checked_bgra_len` 用 `checked_mul`+上限；`ReframeSpec::size_for_aspect`/`even` 对 `parse_aspect("1e10:1")` 之类极端比例夹取到 `MAX_DIMENSION=16384` 且不溢出，非法尺寸 `reframe` 返回空帧；`alpha::decode_frame_with_probe` 校验 `checked_bgra_len`。倒放缺 `source_length` 时 `Compositor::notes()` 记录 "reversed layer has no source_length; time is not mirrored (forward fallback)" 并正向回退（不再静默）。

## 3. 复用检索与依赖（写前检索结论）

| 候选既有实现 | 位置 | 结论 |
| --- | --- | --- |
| ffmpeg 定位 | `crates/editroom-export/src/ffmpeg.rs:58` `locate_ffmpeg` | **复用**：`media.rs`、`export.rs`、示例直接调用 `editroom_export::locate_ffmpeg()` |
| ffprobe 封装 | `crates/editroom-export/src/ffmpeg.rs:98` `ffprobe` | 导出测试复用 `editroom_export::ffprobe` 回读；`alpha.rs` 需要 `pix_fmt`/side_data（`StreamSummary` 未含），自行调 ffprobe JSON |
| 编码器选择 | `crates/editroom-export/src/plan.rs:537–563`（私有） | **未直接复用**（`encoders`/分支私有，且不改其他 crate 源码）；`plan.rs` 顺序为 `h264_videotoolbox` → `libx264`，本 crate 改为 `h264_videotoolbox` → `libopenh264` → `libx264`（LGPL 优先）。移除条件：把共享 `select_encoder` 提到 `editroom-export` 公共 API 后改调它 |
| 视频解码 | `crates/editroom-media/src/video.rs:36` `VideoDecoder`（`frame_at` + `BgraFrame`） | **复用**：`MediaProvider` 普通视频层直接使用；alpha 像素格式/HEVC 层因 `VideoDecoder` 无 alpha 能力查询/回退记录，改走 `alpha.rs` ffmpeg 子进程管道（probe/能力按层缓存）；图片未测试 |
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
  前置素材：`.media/clip-a.mp4`（1280×720@30, 12 s）与 `.media/clip-b.mp4`（1920×1080@30, 10 s），由 `scripts/gen-test-media.sh` 生成到仓库根 `.media`（git-ignored；本 worktree 里可用软链指向主仓库的 `.media`）。示例缺媒体时报错并提示 `scripts/gen-test-media.sh` / `--media-dir`。
  场景：640×360@30 fps、2.4 s（72 帧）。轨道 0：`clip-a.mp4`（0–1.4 s，`source_start 0.5`，`grade.look = warm_print.cube` + 曝光/对比/饱和/温度/色轮/亮度档位）在 0.8–1.4 s Smooth dissolve 到 `clip-b.mp4`（1.4–2.4 s，`source_start 1.0`，look `Golden hour`）。轨道 1：半透明 solid PiP（`Rgba(1,0.55,0.15,0.85)`，scale 0.42，x 0.30，y −0.30，rotation 12°，`Screen` blend，opacity 0.75，EaseOut/Smooth fade；重出后为可见的旋转矩形块）。轨道 2：文字 `Editroom · 你好，世界`（Helvetica 合成粗体 + CJK 回退，size 76，白色，8 px 黑色描边=外扩 8 px，黑阴影 12 blur/6 distance，tracking 2，Smooth fade）。
- `ffprobe.txt`：`ffprobe -v error -show_format -show_streams -count_frames composed_export.mp4` 原样输出（h264 High，640×360，yuv420p，30/1 fps，nb_frames=72，nb_read_frames=72，duration 2.400000，视频 stream bit_rate=405843，format bit_rate=409626，size=122888）。
- 抽帧对比（`compare.txt`）：第 33 帧（PTS 1.10 s，dissolve 中点）直接合成帧 vs 导出 mp4 抽取帧：
  - 平均每通道绝对差 **2.0057 / 255**（阈值 12.0，PASS）；
  - 采样点（BGRA）：(160,100) direct [173,49,182,255] → exported [173,47,183,255]；(320,180) [60,152,142,255] → [60,152,142,255]；(480,90) [51,137,244,255] → [50,138,247,255]；(300,320) [238,0,0,255] → [238,0,1,255]。
  - PNG 两张 640×360：可见 dissolve 混合、**右侧旋转 12° 的斜边 Screen PiP 矩形**（裁剪放大后边界清晰）与带描边/阴影的中英文标题。
- 导出报告（`summary.txt`）：encoder `h264_videotoolbox`，72 帧，2.400 s，122888 bytes，export_ms 6174.7（同机有并行构建，非纯基准口径），media_notes 无回退。
- 性能 benchmark：见 §4.1。

### 4.1 性能数字（1080p 合成）

- 命令（release 二进制，已用评审修复后的最终源码构建）：
  ```
  /usr/bin/time -l /Volumes/DataExt/tmp/cargo-targets/video-render-76d8fefd/release/examples/render_bench 30
  ```
  原始输出在 `bench.txt`（两次运行，均含口径/机器/命令/load）。机器 Apple M4（10 核，16 GB），macOS 27.2.1，Rust 1.100.0，release（opt-level 3）单线程；口径仅 `render_frame`，内存 provider 每次 clone 缓存的 1920×1080 BGRA 源帧，不含文件解码、音频、H.264 编码与上屏；每 case 先 5 帧 warm-up 不计入，测 30 帧。测量时同机有其他会话在编译（两次 load average 31.80 / 28.97），wall time 受核争用波动明显（同一进程 `/usr/bin/time -l` 两次 user 7.11 s / 7.22 s、real 19.92 s / 12.59 s，均含 60 帧计时 + 10 帧 warm-up + 建表/造帧，折算用户态约 100 ms/帧量级）。
  - `single_1080p_graded`（整幅 1080p + Film print look + 曝光/对比/饱和/温色/色轮/亮度档位烘焙 33³，满帧直路径）：
    - run 1：mean **176.41 ms**，median 173.73 ms，p95 285.78 ms，min 101.06 ms，max 327.76 ms（5.7 fps wall）
    - run 2：mean **218.10 ms**，median 198.70 ms，p95 387.89 ms，min 88.51 ms，max 420.00 ms（4.6 fps wall）
  - `three_layer_graded_pip_text`（上述调色底 + 旋转 12° / scale 0.36 / Screen blend / opacity 0.85 的 PiP 层 + 带描边/阴影的 1080p 文字层，文字只栅格化一次）：
    - run 1：mean **322.09 ms**，median 255.66 ms，p95 1024.33 ms，min 126.31 ms，max 1101.59 ms（3.1 fps wall）
    - run 2：mean **130.52 ms**，median 128.45 ms，p95 157.42 ms，min 109.02 ms，max 175.96 ms（7.7 fps wall）
  - 结论：Apple M4 单线程 CPU 实现（纯 Rust、无 SIMD/无并行）在上述并发编译负载下 1080p 调色满帧约 4.6–5.7 fps mean（中位 174–199 ms），三层合成 wall 波动大（中位 128–256 ms），CPU 时间约 100 ms/帧量级；足以离线导出与测试，不作为实时预览路径（P2 预览按 `docs/ARCHITECTURE.md` §3.2 走 GPU/原生视图）。测试机器负载不是安静环境，数字仅作量级参考。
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
- 性能路径：合成器先对每层烘焙 33³ `BakedGrade`（原版 `GradeBaker` 思路）再逐帧查表，并带满帧不透明直通路径；最终 release benchmark 见 §4.1（旧试跑未留可复现日志，不引用）。
- 评审修复后的回归：`cargo test -p editroom-render` 101 passed（首次修复后）→ 补 media/rotation 测试后 103 passed / 0 failed + 1 doctest；`cargo clippy -p editroom-render --all-targets -- -D warnings` 0；随后整套 `scripts/gates.sh` 全 0（见上表与 §7）。

最终门禁（按评审要求用本 worktree 自己的 target dir 运行 `CARGO_TARGET_DIR=/Volumes/DataExt/tmp/cargo-targets/video-render-76d8fefd CARGO_JOBS=2 LOG_DIR=docs/evidence/p2/render/gates scripts/gates.sh`；日志在 `docs/evidence/p2/render/gates/`，`summary.txt` 显示 **GATES GREEN**，全部 10 项 exit 0）：

| 门禁 | 命令 | 退出码 | 耗时 / 日志 |
| --- | --- | --- | --- |
| build | `cargo build --workspace -j 2` | 0 | 1109s（`gates/build.log`） |
| test | `cargo test --workspace -j 2` | 0 | 126s（`gates/test.log`；所有 crate 测试 + doctest；editroom-render 103 tests + 1 doctest） |
| clippy | `cargo clippy --workspace --all-targets -j 2 -- -D warnings` | 0 | 4s 增量（`gates/clippy.log`） |
| fmt | `cargo fmt --all -- --check` | 0 | 1s（`gates/fmt.log` 空） |
| build-evidence | `cargo build -p editroom-app --features evidence -j 2` | 0 | 447s（`gates/build-evidence.log`） |
| clippy-evidence | `cargo clippy -p editroom-app --features evidence --all-targets -j 2 -- -D warnings` | 0 | 34s（`gates/clippy-evidence.log`） |
| api-snapshot | `scripts/api-snapshot.sh --check` | 0 | 1s（`gates/api-snapshot.log`） |
| dup-ledger | `python3 scripts/dup-ledger.py --check` | 0 | 0s（`gates/dup-ledger.log`） |
| dup-selftest | `python3 scripts/dup-ledger.py --selftest` | 0 | 0s（`gates/dup-selftest.log`） |
| smoke | `scripts/smoke.sh` | 0 | 16s（`gates/smoke.log`：`captured 2940x1846 px, 202542 colours` → `SMOKE OK`） |

`gates/summary.txt` 记录日期、HEAD（4eb3662，评审修复前基线）、未提交文件数 18 与每条命令耗时/退出码；日志对应的源码即本轮修复提交的内容（评审修复另起提交，见 §7）。

## 6. 未验证项与剩余风险

1. **HEVC alpha**：本机 FFmpeg 8.1 原生 `hevc` 解码器对 `hevc_videotoolbox -alpha_quality` 生成的 hvc1 alpha 片解出全不透明（测试证实并走回退 note）；是否有任何 FFmpeg 版本/解码器能解 Apple HEVC alpha 未验证（代码按实际解码出的 alpha 决定：一旦解出即使用）。
2. **1D `.cube`**：按每行 RGB 为三条通道响应曲线实现（通道独立查表），仅有合成 identity/invert 测试；未用 DaVinci/Adobe 真实 1D `.cube` 交叉验证。
3. **文字**：逐字排布（无 HarfBuzz shaping），不支持连字/阿拉伯文/印度文复杂脚本与 bidi；TTC 只取 face 0；粗体优先映射系统 bold 文件（Arial Bold/STHeiti Medium 等），仅在主字体本身不是粗体时做合成膨胀近似；字体家族映射是硬编码路径表，仅 macOS 路径在本机验证（Linux Noto/WenQuanYi、Windows Arial/YaHei 路径只写未运行）。中文渲染测试在本机 macOS（Arial Unicode/Hiragino/STHeiti 回退）通过；测试在缺字体/CJK 字体时直接失败而非跳过。
4. **HDR / Log**：未移植 `SourceColor`（HLG/PQ/Apple Log → Rec.709）；`RenderSpec` 按 SDR Rec.709 处理，`project.hdr == Some(true)` 未处理（适配器不报错、按 SDR 合成）。`look_is_log` 仅保留字段。
5. **效果扩展**：ClipEffects 的 mask / green screen / film grain / 剪贴 drop shadow / Hue-Saturation / Levels / 音频 crossfade 未实现（超出本任务清单，留待后续）；`docs/FULL-PARITY.md` 勾选未改（不在本分支 ownership，由 Leader 回填）。
6. **编码器分支**：本机无 `libopenh264`，其参数分支未实跑，仅代码路径；`libx264` 是 ffmpeg 二进制可选的 GPL 编码器，仅在 `h264_videotoolbox` 与 `libopenh264` 都缺失时最后兜底（与 editroom-export 现状一致），本机导出实测用 `h264_videotoolbox`；导出交叉验证只对同机 ffmpeg 抽取帧，未测跨播放器色彩管理差异。
7. **导出格式/平台**：mp4 实测；mov 容器分支只改了临时后缀/扩展名，未单独出证据；Windows `rename` 覆盖已存在目标的行为未验证（Unix 原子替换已测）；取消延迟为每帧检查（帧内不可中断）。
8. **性能口径**：benchmark 只量 `render_frame`（内存 provider 每次 clone 缓存源帧，含 clone/分配），不含文件解码、H.264 编码、音频、上屏；只测 Apple M4 release 单线程；未测 4K/多线程/长时间内存。
9. **适配器**：只读现有 `Project` 字段与 `other` 中已知 JSON 键；未来新模型字段若改名需同步 `project.rs`；`render_spec_from_project` 不检查媒体文件是否存在（由 `MediaProvider`/导出阶段处理并记 note/报错）。`ClipTransform` 的动画字段 `zoom` / `xMove` / `yMove` 未建模到 `TransformSpec`，adapter 不解析（**未验证**，带这些动画的工程会按静态 transform 渲染）。
10. `warm_print.cube` 证据 LUT 为示例脚本确定性生成的 17³ 表，验证 LUT 应用链路而非特定胶片 LUT 的美术效果。
11. **倒放**：`SourceClock` 的镜像时间映射已实现并测试（`reversed + source_length`）；缺 `source_length` 时合成器在 `Compositor::notes()` 记录回退 note（不再静默），未实现原版 `Reverser` 的逆向帧内存缓冲，倒放导出依赖 `editroom-media::VideoDecoder::frame_at` 的向后 seek（功能可用但逐帧 seek 较慢，未做性能/长片测量）。
12. **图片素材**：未测试 jpg/png 等图片层的 `MediaProvider` 路径（probe 判定为 alpha 像素格式时走 pipe；否则先试 `VideoDecoder`，打不开回退 pipe）——仅代码路径，未出测试/像素证据。
13. **Alpha overlay 逐帧子进程**：`MediaProvider` 已把 `ffprobe` 探测与 HEVC `-decoders` 能力检测按层缓存（每层一次），但每帧 alpha 解码仍 spawn 一次 ffmpeg（未做常驻流式解码器/限流）；短 overlay 可用，长 alpha overlay 导出的性能未测。

## 7. 独立评审修复记录（ACCEPT WITH CHANGES）

P1（3 项全部修复，含重出证据）：

1. **Solid 层 transform + 不调色**：`src/compositor.rs` 的 `composite_solid` 改为与 media 相同的 fit→transform→逆变换路径（包围盒裁剪 + 逐像素逆映射，纯色无需双线性插值），并支持 position/scale/rotation/opacity/wipe/blend；`Compositor::new` 只为 `LayerSource::Media` 加载 `.cube` 并烘焙 `BakedGrade`，solid/text 的 grade 被忽略（原版 `CompositionBuilder.swift:212`）。测试：`compositor::tests::solid_honours_transform_scale_offset_rotation_and_opacity`（含非方画布 90° 旋转）、`solid_layers_are_not_graded_while_media_layers_are`；`export::tests::exported_frame_matches_direct_composition_within_threshold` 改为真实像素断言（scale 0.5 solid 的中心红、角蓝、边界内外）后再比较导出帧。`composed_export.mp4`/两张 PNG/`compare.txt`/`ffprobe.txt` 已重出：`frame_direct_1.10s.png` 右侧可见旋转 12° 的斜边 Screen PiP 矩形（非整幅洗色）。
2. **文字描边半宽 + 合成粗体条件**：`src/text.rs` 描边膨胀半径由 `outline_px/2` 改为 `outline_px`（原版外露 outlineW；pad 已按 outlineW），`bold_radius` 仅在 `spec.bold && !chain.primary_is_bold` 时启用（主字体文件名含 bold/demi/heavy/black/medium 视为已是粗体面），小字号合成加粗半径向上取整。测试：`outline_width_expands_bbox_by_the_full_width_on_each_side`（四边各扩约 12 px，width=12,k=1）、`bold_face_is_not_synthetically_emboldened_again`。
3. **画布/帧尺寸与时间校验**：`src/frame.rs` 新增 `MAX_PIXELS=64_000_000`、`MAX_DIMENSION=16_384`、`checked_bgra_len`（`checked_mul`），`Frame::try_filled`/`from_bgra`/`pixels` 受检；`src/spec.rs` 新增 `validate_render_spec` 并由 `Compositor::new` 与 `render_spec_from_project` 调用（尺寸上限、fps/start/duration/fade/transform/ramp/transition 有限、`start<=end`、`duration>=0`、`fade>=0`、文本布局值有限）；`src/alpha.rs` 解码前用 `checked_bgra_len` 校验并拒绝超限帧；`src/reframe.rs` `even`/`size_for_aspect` 受检并夹取到 `MAX_DIMENSION`（`parse_aspect("1e10:1")` 不再溢出），非法尺寸 `reframe` 返回空帧。测试：`frame::tests::frame_size_limits_reject_overflow_and_oversize`、`reframe::tests::extreme_aspects_are_clamped_and_never_overflow`、`compositor::tests::validation_rejects_bad_sizes_times_and_transitions`、`project::tests::adapter_rejects_oversized_project_and_clamps_fades_like_clamp_fades`。

P2（已修项）：

- 重叠 fade 用 `min` 且按 `clipFades` 夹取：`src/compositor.rs` fade 计算（`fade_in/fade_out` min，`fade_out <= duration - fade_in`）；adapter `src/project.rs` 同步夹取；测试 `compositor::tests::overlapping_fades_use_min_not_product_and_clamp_like_clamp_fades`、project fade clamp 测试。
- title 不应用 blend/transform/grade：adapter `layer_from_clip` 对 `ClipKind::Text` 置默认 transform、`BlendMode::Normal`、默认 grade；测试扩展 `adapter_parses_text_style_and_outline_shadow`（title 带 screen/opacity/transform 被忽略）。
- `ClipTransform` 动画字段 `zoom`/`xMove`/`yMove`：adapter 不解析，已在 §6 风险 #9 明确列为未验证。
- `MediaProvider`：空 path 记 note 并跳过；`ffprobe` 探测与 HEVC `-decoders` 能力按层缓存（`Slot::Pipe { probe, hevc_support }`），逐帧不再重跑 ffprobe；notes 去重并封顶 32 条 + 截断标记；测试 `media::tests::empty_media_path_is_recorded_and_skipped`、`notes_are_deduplicated_and_capped`。
- 倒放缺 `source_length`：`Compositor::notes()` 记录 \"reversed layer has no source_length; time is not mirrored (forward fallback)\" 并正向回退；测试 `reversed_layer_without_source_length_records_a_note_and_falls_back_forward`。
- `alpha.rs`：`probe_alpha`/`decode_frame_with_probe` 使用 `std::path::absolute`（`-` 开头路径安全）；测试夹具缺 ffmpeg 时直接失败（`require_ffmpeg`），不再静默 ok。
- `.cube`：`MAX_CUBE_BYTES = 64 MiB`，`load` 先 metadata/take 检查并返回 `LutError::TooLarge`；测试 `load_rejects_files_above_the_64_mib_limit`（稀疏文件）；文档说明 `MAX_3D_SIZE=128` 相对原版 256 的内存上限理由。
- 导出路径：`ExportOptions` 新增 `overwrite: bool`（默认 false，存在目标拒绝）与 `protected_paths`；自动拒绝 output 等于输入 media 路径或 protected path；空时间线（`total_frames()==0`）直接报 `InvalidSpec`；`ChildGuard` 在取消/错误/`on_progress` panic 时 kill+reap，`TempGuard` 清临时文件；`available_encoders` 10s 超时并 kill+reap（测试 `encoder_query_times_out_and_reaps_the_child`）；删除死代码 `spec_layers_noop`。测试：`existing_output_is_refused_unless_overwrite_is_set`、`output_may_not_equal_input_media_or_protected_paths`、`empty_timeline_is_refused_instead_of_exporting_one_frame`、`progress_panic_still_kills_and_reaps_and_cleans_temp_files`。
- 测试缺 ffmpeg/字体/粗体面/CJK 字体：改为在门禁机上断言存在（`require_ffmpeg`/`require_font`/`cjk_font_present`/粗体面 find+expect），不再静默 return ok。
- REPORT 修正：`editroom-export/src/plan.rs` 顺序为 videotoolbox→libx264，本 crate 插入 libopenh264 之前并非同序；删除无日志支撑的“500–700 ms/帧 / 3×”句；图片解码路径改为明确未测试（§6 #12）；补 `.media/clip-a|b.mp4` 由 `scripts/gen-test-media.sh` 生成的前置说明与示例报错提示。
