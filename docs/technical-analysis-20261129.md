# 壹鸣（cocole-iced）v0.5.0 技术分析与优化建议

> 分析日期：2026-11-29 · 范围：src/ 全部 32 个源文件（约 2.5 万行）、Cargo 配置、构建与发布链路
> 定位：纯 Rust 桌面应用（iced 0.14 + wgpu + ONNX Runtime），无 WebView/Electron

---

## 一、总体评价

**结论先行：这是一份工程质量明显高于典型独立项目的代码库。** Elm 架构贯彻得很彻底，最难写对的那类东西（异步竞态、世代校验、取消令牌、缓存生命周期）都做对了，且有单测覆盖关键纯函数。主要短板不在代码本身，而在**构建环境（SMB 盘）、跨平台假设、以及个别内存峰值风险点**。

### 做得好的（值得保持的设计）

| 领域 | 做法 |
|---|---|
| 异步竞态 | 全链路世代号（load_seq / recompute_seq / export_seq / render_seq）+ watch 取消令牌，过期帧一律丢弃，连点/换图/切模型都不会串帧 |
| 线程模型 | `spawn_blocking` 复用线程池；批量流水线「解码 N+1 ∥ 推理 N」；缩略图串行 + channel(4) 背压防内存峰值 |
| 缓存体系 | ONNX Session 按模型终身缓存 + 空闲清扫；色键场 FieldCache 跨参数复用；腐蚀缓存键控失效；SVG 按 (id,w,h) 光栅缓存；i18n OnceLock HashMap |
| 显示内存 | 两级金字塔（preview ≤2048 长边 / full 受 8192 保护），zoom<1 时 GPU 上传量按面积锐减；Handle 零拷贝包装 |
| 健壮性 | config 原子写（tmp+rename）+ sanitize 钳制越界值（防 `RgbaImage::new(t,t)` 巨量分配）；DirectML 静默垃圾/ OOM 自动降级 CPU；panic hook 落盘 |
| 渲染正确性 | 双 Canvas 分 layer 解决 wgpu 固定栅格顺序；Canvas 本地坐标约定有注释沉淀 |

---

## 二、性能检查结果（按影响排序）

### P1 · 构建速度：SMB 盘是最大的性能税 ⭐建议最优先处理

`[profile.dev] incremental = false` 的根因是项目在 SMB 网络盘（锁文件删除失败 os error 5、多机共享 target 冲突）。目前每次改源码全量重编单 crate（~18-26s），且链接、文件 IO 全走网络。

**建议**：把 `target` 目录移到本地 SSD，恢复增量编译：

```toml
# .cargo/config.toml
[build]
target-dir = "C:\\cargo-target\\cocole-iced"   # 本地盘
```

只此一项，日常迭代时间预计可降到秒级（增量编译恢复后改 shell.rs 这类单文件通常 <3s）。注意多机共享时每台机器用自己的 target-dir，`Cargo.lock` 仍在盘上共享。

### P2 · 批量导出流水线存在内存积压风险

`batch_export_stream`（page_work.rs:1999）解码线程 → 处理线程用的是 **`unbounded_channel`**。批量导入几十张大图时，若推理（尤其 CPU 路径）慢于解码，解码线程会无背压地囤积整图 RGBA——4000×3000 约 46MB/张，50 张积压即 2.3GB。

对比：缩略图链路 `thumb_stream` 已经用 `channel(4)` 做了背压，批量导出却没有。

**建议**：`unbounded_channel` 改 `tokio::sync::mpsc::channel(2)`（解码预取 1-2 张足够喂饱推理），一行改动消除最坏情况下的内存尖峰。证件照页批量已有单槽 prefetch，无此问题。

### P3 · `persist()` 同步落盘挂在高频消息上

page_work.rs 有 13 处、page_idphoto 的 `SetZoom`/`SetSpec`/`SetRender` 等每个滑块 tick 都直接 `config.save()`（同步序列化 + tmp + rename）。文件只有几 KB、本地盘单次 <1ms，不至于卡 UI，但拖动滑块会产生大量无谓磁盘写（SMB 配置目录时更明显）。

**建议**：给 persist 也套用项目里已有的 debounce 模式（`debounce_seq` 同款：滑块 tick 只置 dirty，500ms 静止后或退出/失焦时落盘）。改动小、收益是消除写放大。

### P4 · 启动路径

- `load_cjk_fonts()` 同步 `fs::read` 约 20MB 的 `msyh.ttc`（+Bold）。有计时日志，若 boot 日志显示字体占比高，可与 wgpu 适配并行化（`iced::application` 构建 prior 运行，用 std::thread 提前读，主线程 join）。
- 模型目录扫描已后台化 ✓。首个 ONNX 会话加载（BiRefNet 10-15s）已有会话缓存 ✓，可再进一步：**启动后空闲时预热上次使用的模型**（静默 `get_or_load`），首次抠图从 10s+ 降到推理耗时本身。

### P5 · 渲染帧路径（现状良好，两项留意）

- SpinnerTick 20fps 仅在 busy/loading 期间激活，空闲零订阅 ✓。busy 期间每 tick 全 view 重建 + 整窗重绘——wgpu 下可接受，且浮层动画已做 7 档 SVG 光栅缓存。
- `trf()` 每次调用分配 String；busy 期间每帧 view 重建有几十次。数量级无害，不必改。
- 留意点：`WGPU_BACKEND=dx12` 硬编码（main.rs:89，为避免与 DirectML 冲突是有意的），但**无 `#[cfg(windows)]` 守卫**——见下文可移植性。

### P6 · 工作台状态内存（有清理，建议加一条防御）

`WorkState` 同时持有 `src(Arc)` + `result` + `mask` + `base` + 4 个 Handle + 双层金字塔。`base`/`mask` 在换图/裁剪/旋转时都有清理点 ✓。大图（48MP）下单图常驻约 200-300MB 属正常水位。可加的防御：**载入新图时若旧图分辨率 > 20MP，在 release 构建打一条内存日志**，方便发布后从 app.log 观察真实水位。

---

## 三、可移植性 / 健壮性隐患

1. **`WGPU_BACKEND=dx12` 无平台守卫**（main.rs:89）。字体候选表已为 macOS/Linux 留了路径，但 dx12 在非 Windows 上会让 wgpu 找不到后端直接失败。建议 `#[cfg(windows)]` 包裹，非 Windows 交给 wgpu 自动选择（注意 macOS 上 DirectML 本就不注册，自然回退 CPU/Metal）。
2. **`models/`、`ort-libs/` 随项目路径解析**——发布包结构依赖 exe 相对位置，NSIS 安装链路已覆盖；若未来出 portable zip，记得把 `ort-libs` 的 DLL 与 exe 同目录（load-dynamic 的搜索路径文档已写明，保持即可）。
3. **directml feature 在所有平台编译**——ort 的 directml 绑定在非 Windows 下是 no-op 依赖，无害，但可加 `[target.'cfg(windows)'.dependencies]` 收紧（可选）。

---

## 四、优化建议汇总（按性价比排序）

| # | 建议 | 改动量 | 预期收益 |
|---|---|---|---|
| 1 | ✅**已落地** target 移本地盘（用户环境变量 `CARGO_TARGET_DIR=C:\cargo-target\cocole-iced`）+ 恢复增量编译 | 2 处 | 日常迭代 20s → 3-7s（已实测） |
| 2 | ✅**已落地** 批量导出解码 channel 改有界(2) + blocking_send | 1 处 | 消除大批量内存尖峰（GB 级） |
| 3 | persist 滑块防抖（复用 debounce 模式） | ~30 行 | 消除拖滑块写放大 |
| 4 | 启动空闲预热上次模型 | ~15 行 | 首次抠图省 10s+ |
| 5 | WGPU_BACKEND 加平台守卫 | 1 行 | 解锁跨平台构建 |
| 6 | 字体加载并行化 | ~10 行 | 启动省 ~50-150ms |
| 7 | release 增加 `panic = "abort"`？**不建议**——panic hook 落盘需要 unwind，保持现状 | — | — |
| 8 | 大图载入内存水位日志（release） | ~5 行 | 线上内存可观测 |

不建议动的：会话缓存、金字塔、世代号体系、双 Canvas 分层——这些是当前性能与正确性的地基，动前请三思。

---

## 五、扩展建议

### 5.1 短期（契合现有架构，改动小）

1. **CLI 批量模式**：已有 `--dump-mask` 诊断子命令和 headless 批量管线（`batch_export_stream` 完全不依赖 UI），加 `cocole-iced --batch <dir> --model nn:modnet --out <dir>` 即可获得无人值守导出能力——对电商用户是刚需，也方便 CI 冒烟测试。
2. **证件照接入人脸检测**：`ModelCategory::FaceDetect`（SCRFD/YuNet）已在分类里但「不参与推理」。接上后可做：自动裁切构图（按五官位置对齐规格）、瞳距/头部占比质量检查（不合格项在队列标黄）。这是证件照工具的差异化能力，且模型发现/会话缓存全部现成。
3. **导出 EXIF 保留 / JPEG 质量选项**：`core/image.rs` 编码链路集中，加质量滑块和 Orientation 处理成本低。
4. **批量结果重试 UI**：`batch_out_dir` + 失败列表数据都在，补一个「重试失败项」按钮即可。

### 5.2 中期

5. **推理后端矩阵**：DirectML 已有自动降级。可加 CUDA EP（用户自备 DLL，插件机制同款）与 CoreML（macOS/ANE）；会话缓存的 key 已是模型 id，加 EP 维度即可。
6. **模型插件清单化**：目前靠文件名启发式识别（`model_category`）。加一个可选的 `model.json` 侧车文件（类别/输入尺寸/展示名/推荐用途），用户第三方模型就能正确分组并声明输入边长，不再依赖命名约定。
7. **质量评分**：抠图完成后在小图上算边缘 alpha 直方图 / 连通域复杂度，给出「边缘质量：优/良/需检查」提示——纯 CPU、几毫秒，对批量场景价值大。
8. **历史记录扩展**：`History` 已支持撤销快照；可加跨会话的「最近文件 + 参数快照」（config 里已有 recent，补参数即可）。

### 5.3 工程侧

9. **CI**：`.github` 已存在。建议补：`cargo test`（sanitize/pyramid/fit_side 等纯函数测试很宝贵）+ `cargo clippy -- -D warnings` + release 构建产物 smoke（启动即退）。SMB 盘不影响 CI（CI 拉仓库副本）。
10. **模块拆分**：page_work.rs 3371 行、app.rs 2519 行。建议按「状态结构 / update 分支 / view 构建」三拆（不搬家逻辑，只分文件），后续维护成本显著下降。
11. **崩溃可观测**：panic hook 已落盘；配合 P6 的内存日志，可形成最小可用的问题诊断闭环，无需引入上报 SDK（符合本地隐私卖点）。

---

## 六、风险清单（不紧急，但要知道）

| 风险 | 位置 | 说明 |
|---|---|---|
| unbounded_channel 积压 | page_work.rs:2001 | 见 P2 |
| dx12 硬编码 | main.rs:89 | 见三-1 |
| `sanitize` 未覆盖的字段 | config.rs | 现有钳制很全（有单测），新增配置字段时记得同步补 |
| DirectML arena 显存不归还 | nn.rs:836 注释 | 已有 sweep 机制；用户长时间批量 + 反复换模型时显存可能爬高，重启可解 |
| 图标 SVG 自有解析器 | ui/icons.rs | 独立实现的 SVG 子集解析 + tiny-skia，新增图标若用到未支持特性会静默画不出——新增图标后需目检 |

---

*分析基于对 src/ 全部模块、Cargo.toml/.cargo/config.toml、pyramid/nn/matting/page_work/page_idphoto 热路径的逐段阅读；关键结论均标注了文件与行号，可复核。*
