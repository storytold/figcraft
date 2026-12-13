# 计划：把本地 GPU 画布工作（以 PR #1456 为准）成功合并到 main

## Summary

目标：让本地这条 GPU 画布工作最终**合入上游 `storytold/figcraft` 的 `main`**。经核实，唯一现实、且已被上游正式追踪的载体是 **PR #1456（分支 `pr/gpu-canvas`，P1-P11，作者 culiulemon，bflatastic 正在 review）**。本次会话产生的 `port/gpu-canvas`（P1+P2+P3）已确认是 #1456 的重复子集，PR #3645 已关闭，不参与合并。`master/experiments` 仅是本地参考线（base 更旧、缺 bflatastic 在 #1456 上推的 7 个修复）。

真正的工作难点不是"解决冲突"，而是：**main 自 2026-11-01 以来前进 4,768 个提交，把 GPU 路径要对齐的 CPU 参考渲染器大幅重写了**（`glass.rs` +1019、`draw.rs` +964、`shadow.rs` +216、`fx.rs` +219）。所以核心 = rebase 到最新 main + 把 GPU 的 glass/shadow 移植到 main 新模型 + 修掉 review 的 8 条 + 修冲突 + CI 全绿 + 合并。

## Current State Analysis（基于实际探查）

### 分支与分歧（`git rev-list --left-right --count`）
- `origin/main` = `15c3e93f3`（2026-12-13）。本地 `main`/`master/main` 落后它 4,768 个提交，需先 `git fetch`。
- 载体 `pr/gpu-canvas` = `76ed7f412`，相对 `origin/main`：**ahead 25 / behind 4117**。**mergeable = false (dirty)**。
- `port/gpu-canvas` = `e4471bb8e`（本会话），`port..pr` 领先 1、落后 25；`pr` 含 `port` 全部历史（`port` 是 `pr` 的祖先链上早期状态）。→ 以 `pr` 为准即天然包含 `port` 内容，无需另并。
- `master/experiments`：相对 `origin/main` ahead 96 / behind 4117；含 `pr/gpu-canvas` 没有的 7 个本地提交（如 `13b464859 GPU canvas: a drop shadow beside a background blur stays on the GPU`、`7a36cc74a` lockfile）。但缺 bflatastic 在 #1456 上推的 7 个提交（`776d87d11`/`76ed7f412`/`77d0f0f3d`/`1c3d8d06a`/`c90b513da`/`7d45beeb2`/`b6d7facb5`）。→ **默认不并入 experiments**，仅评估其中确有价值的两三个 GPU 修复是否摘取。

### 冲突面（merge-base = `bd920fc7d` 2026-11-01）
- 上游自 base 改了 1,780 个文件；PR 改 64 个；**两边都改的 42 个 = 潜在冲突文件**（`crates/render/src/{glass,shadow,draw,fx,backdrop,lib,pattern,retained,lod_tests}.rs`、`crates/ui-egui/src/{canvas.rs,canvas/render.rs,canvas/render_worker.rs,app.rs,dialogs.rs}`、`apps/figcraft/src/{main.rs,graphics.rs}`、`crates/engine/src/{prefs.rs,cmd/view.rs}`、`Cargo.*`、`docs/*`、`packaging/windows/*`、`xtask/src/layers.rs`）。
- **`crates/gpu/` 在 main 上不存在**（PR 独有）→ gpu crate 不会冲突，但它 `use figcraft_render::{Accelerator, GlassPaint, Pixmap}`、`figcraft_render::fx::*`、`backdrop::*` 等，需随 main 的 CPU API 变化调整调用。
- **关键架构事实**：PR 在 `crates/render/src/fx.rs` 新增 `Accelerator` trait + `set_accelerator()` seam（`pub use fx::{Accelerator, GlassPaint, set_accelerator}`），main 上**没有**这个 seam。移植时要让这条 seam 与 main 新版 `fx.rs`/`glass.rs`/`shadow.rs` 对齐。

### 尚未处理的 review（bflatastic @ `76ed7f4`，8 条 major）
独立 / 缓存类（可直接修）：
1. `crates/render/src/layers.rs:255` `subtree()` 按 `n as *const Node` 地址哈希；缓存 `put()` 只留根 `Arc` → `Arc::make_mut` 原地改未共享后代不变地址 → 陈旧图层。
2. `crates/gpu/src/scene.rs:909` `shadow_key(mask,…)` 只喂 mask，被遮罩兄弟改动（bounds 不变）→ key 不变返回旧合成。
3. `crates/gpu/src/mix.wgsl:96` `t = clamp(t0 + pos.x*tx + pos.y*ty)` 多加一次半像素（`t0` 已含半像素）→ 短 ramp 偏差。
4. `crates/gpu/src/canvas.rs:763` `scale_px(x, scale)` 的 `.max(1.0)` 让 0 起始 crop 丢首行/列并位移。
5. `crates/gpu/src/scene.rs:1046/1060` `snap = (v*scale).round()/scale` 与阴影 offset 在设备空间应用不一致 → 200% 下位移减半。
需移植到 main 新模型：
6. `crates/gpu/src/glass.wgsl` 仍是旧二次折射+指数高光，main 已换透镜轮廓+边缘光（`crates/render/src/glass.rs` 新版为准）。
7. `crates/gpu/src/canvas.rs:268-286` `render()` 无条件轮转双缓冲 → UI 正显示的纹理可能被覆写。
8. `packaging/windows/package.ps1:66` `Resolve-DxcRelease` 的 `Write-Output "==> DXC…"` 仍可能混入返回值（`76ed7f412` 加了 SHA 校验但没除公告）。

### 检查门槛（本仓库 AGENTS.md / xtask）
`cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`（含 #1456 的 `crates/gpu/src/canvas_tests.rs` 逐像素 CPU-vs-GPU 对拍）、`cargo xtask layers`、`cargo xtask assets`、`cargo xtask parity`、wasm 检查。CI 由 `storytold/craft-common-actions` gate 跑。

## Proposed Changes

### 阶段 0 — 准备与基线（只读 + fetch）
- `git fetch origin` 拿到最新 `origin/main`（本地落后 4768）。
- 基于 `master/pr/gpu-canvas` 新建工作分支（不改远端 `pr/gpu-canvas`，避免污染正在 review 的 PR）：`git switch -c gpu-canvas/rebase-main master/pr/gpu-canvas`。
- 记录基线：在未改动前先 `cargo xtask layers` / `cargo test -p figcraft-gpu` 确认当前分支自洽（作为移植前的对照）。

### 阶段 1 — rebase 到最新 main（先机械合，再手修）
- `git rebase origin/main gpu-canvas/rebase-main`（或 `git merge origin/main`，PR 历史惯用 merge，二者择一；建议 **merge** 以保留 #1456 的 merge 历史、减少 review 噪音）。
- 按冲突面 42 文件逐个解冲突。**策略**：
  - `crates/gpu/**`（PR 独有）→ 保留 PR 版，仅随 main API 调整。
  - `crates/render/src/{fx,glass,shadow,draw,backdrop}.rs` → **以 main 新版为主体**，把 PR 的 `Accelerator`/`GlassPaint`/GPU 钩子重新贴到 main 新结构上（这是本阶段最难处，见阶段 2）。
  - `crates/ui-egui/src/{canvas*,app,dialogs}`、`apps/figcraft/src/{main,graphics}` → 以 main 为底，重贴 GPU 偏好开关、渲染 worker 的 GPU 分支、`set_render_state`。
  - `Cargo.toml/Cargo.lock` → 保留 main + 增补 `figcraft-gpu` 及 vello/wgpu 依赖；`cargo update -p figcraft-gpu` 收敛 lock。
  - `docs/*`、`packaging/*`、`xtask/src/layers.rs` → 手工合并，保留双方信息。
- 目标：`cargo check --workspace` 能编译（先不追求测试全绿）。

### 阶段 2 — 把 GPU glass/shadow 移植到 main 新渲染模型（核心工作量）
- 以 main 的 `crates/render/src/glass.rs`（+1019）为新基准，重写 `crates/gpu/src/glass.wgsl` 的透镜轮廓/边缘光公式，使其与 CPU `glass.rs` 逐像素一致（复用 #1456 已建立的 `the_gpu_glass_matches_the_cpu_canvas` 对拍测试来验证）。
- 同法对齐 `crates/gpu/src/shadow.{rs,wgsl}` 与 main 新 `shadow.rs`（圆角/任意轮廓/内阴影）。
- 顺带在这一步修 review #6（glass 模型）、#7（双缓冲覆写）。因 main 已重写这两块，旧实现本就对不上，等于重做对齐。

### 阶段 3 — 修 review 的独立 bug（阶段 1 编译通过后）
- #1 `layers.rs:255`：`subtree()` 改为**按值哈希**（复用 `scene.rs::node_hash` 的 serde 值哈希），`put()` 保留整棵子树 Arc 并逐项 `ptr_eq`，或值哈希后无需存地址。
- #2 `scene.rs:909`：`shadow_key` 纳入 `content` 内所有兄弟的 `content_hash`。
- #3 `mix.wgsl:96`：用整数像素中心 `c=vec2<i32>(pos.xy)` 的 `f32(c.x)/f32(c.y)` 代入 ramp，去掉重复半像素。
- #4 `canvas.rs:763`：原点转换用 `(v*scale).round() as i32`（可 0），仅尺寸夹 1；不要把原点 `max(1)`。
- #5 `scene.rs:1046`：阴影 offset 在设备像素空间 `round`（`(offset*scale).round()/scale` 后传入文档空间，或直接把 translate 放进已含 scale 的变换链对齐）。
- #8 `package.ps1:66`：`Write-Output` → `Write-Host`（不污染管道），或 `return ,$unpacked`。
- 每条补/改一个 `crates/gpu/src/canvas_tests.rs` 的对拍或单元测试（沿用 `the_gpu_*_matches_the_cpu_render` 风格）。

### 阶段 4 — 全量检查与 CI
- 本地跑齐：`cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`（含 gpu 对拍）、`cargo xtask layers`、`cargo xtask assets`、`cargo xtask parity`、wasm 目标 check、（可选）`cargo xtask ci`。
- 推送工作分支到 fork（`master` remote = `culiulemon/figcraft`），让 gate CI 跑；`gh pr checks --watch --interval 60` 单次等待，不轮询。

### 阶段 5 — 更新 PR #1456 并合并
- 把 rebase/移植后的分支推到 `pr/gpu-canvas`（或推新分支后在 PR 里改 base/head，取决于维护者偏好——**先征询**）。
- 在 PR 回复 bflatastic：逐条说明 8 条的处理、glass/shadow 已移植到 main 新模型、CI 结果。
- 等维护者批准 + CI 全绿后**由维护者合并**（本仓库规则：合并/批准属"新提交无法撤回"的动作，须维护者执行或明确授权）。

### 阶段 6 —（可选）并入 master/experiments 的价值提交
- 逐一评估 experiments 独有的 GPU 相关提交（如 `13b464859 drop shadow beside background blur`）是否确为 #1456 缺失且不冲突；有价值的以独立小 PR 或补丁形式提交，**不整条并**。

## Assumptions & Decisions
- **决策**：载体 = PR #1456 / `pr/gpu-canvas`；`port/gpu-canvas` 与已关的 #3645 不参与；默认不并入 `master/experiments`（仅个案摘取）。
- **决策**：先 fetch 最新 main；工作在新分支 `gpu-canvas/rebase-main` 上进行，不改远端正在 review 的 `pr/gpu-canvas`，直到阶段 5 明确推送策略。
- **假设**：`crates/gpu/` 在 main 不存在，gpu 代码整体随 PR 引入，冲突集中在其对 `figcraft_render` 的调用与新 CPU API 的对齐。
- **假设**：合并动作（merge / approve / push 到受保护分支）需维护者执行；本计划产出的是"可合并、CI 绿、review 已回应"的分支，最终 merge 由维护者完成（受 AGENTS.md 规则约束，执行前需再次确认授权）。
- **风险**：glass/shadow 移植量可能很大（main 侧 +1000/+2000 行量级改动）；若移植中发现 #1456 的 GPU 实现架构与 main 新渲染器冲突过深，需退化为"分阶段 PR"（本计划阶段 2 若失控，改用阶段化交付，见 Verification 的止损点）。

## Verification
- 每阶段结束的门槛：
  - 阶段 1 结束：`cargo check --workspace` 通过（0 error）。
  - 阶段 2 结束：`cargo test -p figcraft-gpu`（含 `the_gpu_glass_matches_the_cpu_canvas`、`the_gpu_drop_shadow_matches_the_cpu_render`、`the_gpu_background_blur_matches_the_cpu_render`）全绿。
  - 阶段 3 结束：新增/改动的对拍测试全绿，且 `cargo clippy -p figcraft-gpu --all-targets -- -D warnings` 0 warning。
  - 阶段 4 结束：上列全部本地检查 + wasm 通过；远端 gate CI 全绿。
- **止损点（关键）**：若阶段 2 的 glass/shadow 移植在合理投入内无法达到 CPU 逐像素对拍一致，则改为"分阶段交付"——先交付 rebase+非 glass/shadow 部分（编译绿、相关测试绿），glass/shadow 另立跟进 PR，并在 #1456 说明。此分支仍朝"最终合并"前进，只是拆成多步。
- 最终验收：PR #1456 显示 `mergeable=true`、CI 全绿、bflatastic 8 条 review 均已回复/解决、维护者批准并合并进 `main`。
