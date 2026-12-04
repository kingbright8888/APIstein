# APIstein v2.0 任务清单

勾选规则：只有对应命令实际通过才打勾。`[ ]` 表示未完成或未验证。命令缩写：

- **U** = `cd src-tauri; cargo test --lib`（48 个单元测试）
- **I-golden / I-mock / I-flows / I-stress** = `cargo test --test golden_path | mock_engine | flows | stress_ai`
- **E-golden / E-full** = `cd e2e; node --experimental-sqlite golden.mjs | full.mjs`（驱动真实 exe，再从外部读 SQLite）
- **B** = `cd ui; npm run build`；**C** = `cd src-tauri; cargo check`；**L** = `cd ui; npm run check:i18n`

## 批次 0：工程底座
- [x] 0.1 Tauri 2 + Vue 3 + Pinia + Vite 脚手架、图标、`dispatch` 命令 (FR-58) — C B，E-golden
- [x] 0.2 SQLite 打开、WAL、外键、v1→v4 迁移与迁移前备份 (FR-60) — U（`db::tests` 三项含 v1 备份迁移）
- [x] 0.3 脱敏、JSONPath、模板渲染 (FR-21 FR-42 FR-62) — U（redact / jsonpath / template）
- [x] 0.4 冰川主题壳体、命令面板 (FR-11 FR-16) — E-full

## 批次 1：首批主流程（离线）
- [x] 1.1 OpenAPI 3.x / Swagger 2.0 本地文件解析 (FR-70) — U（openapi）、I-golden
- [x] 1.2 离线生成接口目录 + 关联 Mock，`applyBundle` 写库 (FR-71) — I-golden、I-flows
- [x] 1.3 Axum Mock 启停、路由匹配 (FR-41) — I-golden、I-mock
- [x] 1.4 `http.send`、断言、脱敏历史 (FR-18 FR-20 FR-21) — I-golden、E-golden
- [x] 1.5 历史读取与回放，重启后可读 (FR-52) — I-golden（关闭 Core 后重开）、E-golden（重启 exe）
- [x] 1.6 前端：智能体三步、调试、历史 (FR-09 FR-17) — E-golden
- [x] 1.7 集成测试与桌面重启回放 (FR-59) — I-golden、E-golden（含从解压后的发布包以默认 `data\` 目录运行）

## 批次 2：导入与源码扫描
- [x] 2.1 Java/Spring 扫描器，排除与敏感文件屏蔽 (FR-01..FR-05) — U（scanner 三项）、E-full
- [x] 2.2 4 级中文说明、OpenAPI 3.0.3 / Markdown 导出并重新导入 (FR-06 FR-07) — U、E-full
- [x] 2.3 扫描预览与确认卡、`confirmed` 强制 (FR-08) — U、I-stress（聊天贴路径 `files_read == 0`）、E-full
- [x] 2.4 cURL、Postman、Markdown/文本、分块与 Token 脱敏 (FR-24 FR-70) — U（docimport）、I-flows
- [x] 2.5 3 态 Diff、智能合并、登录态串联、侧栏导入浮层 (FR-72 FR-73) — I-flows、E-golden
- [x] 2.6 离线 Mock 生成与 AI 增强入口，输入 ≤ 512 KiB (FR-10) — I-stress（假 OpenAI 端点、512 KiB 拒绝、Schema 拒绝）
- [ ] 2.7 截图识图（需视觉模型） (FR-70) — 无模型时返回 `no_vision_model` 已测（I-flows、I-stress）；真实视觉模型调用**未验证**

## 批次 3：调试器与交互壳
- [x] 3.1 Params/Headers/Auth/Body/断言/提取 (FR-18 FR-19) — E-full
- [x] 3.2 响应四视图、AI 解释、转 Mock (FR-20) — U（断言严格类型）、E-full
- [x] 3.3 就地编辑、草稿保留、蓝点、`Ctrl+S` (FR-12 FR-25) — E-full（切换后 100% 保留，保存后 SQLite 已写）
- [x] 3.4 导航栈 50 步、`Ctrl+K`、两行侧栏、悬停滚动条 (FR-13..FR-16) — E-full
- [x] 3.5 目录批量运行器 (FR-22 FR-23) — I-flows（runSuite）、E-full

## 批次 4：Mock
- [x] 4.1 规则链 AND/OR 与全部比较算子 (FR-42) — I-mock
- [x] 4.2 模板、响应头、预设、一次性 503 并发只命中一次 (FR-42 FR-43 FR-44) — I-mock（30 并发 1 次 503，预设自撤销）
- [x] 4.3 透传、LAN 密钥、冲突路由、退出重置 (FR-41 FR-47) — I-mock
- [x] 4.4 敏感值 keyring 托管 (FR-48) — I-mock、I-stress（Git 同步无泄漏）
- [x] 4.5 日志底条、AI 转规则、载入调试器 (FR-45 FR-46) — I-flows、E-full

## 批次 5：异常矩阵
- [x] 5.1 本地派生（鉴权、边界、幂等、Mock 联动），零网络调用 (FR-26..FR-30) — U、I-flows（日志数不变）
- [x] 5.2 运行、判定、批次与样本落库 (FR-31 FR-32) — I-flows、E-full
- [x] 5.3 Patch 编辑器与 Diff (FR-66) — I-flows（preview）、E-full
- [x] 5.4 CSV/JSON 用例导入与模板 (FR-67) — U、I-flows、E-full
- [x] 5.5 模糊字典（4 套内置 + txt） (FR-68) — U、I-flows、E-full

## 批次 6：数据集与压测
- [x] 6.1 数据集导入、托管/流式、SHA256、敏感列、预览 ≤ 20 行 (FR-61 FR-65) — U（含 14 万行流式）、E-full
- [x] 6.2 动态变量与 4 种消费策略 (FR-62 FR-63) — U、I-stress（unique_once 恰好耗尽后优雅结束）
- [x] 6.3 三种模型、QPS 限速、HDR 分位、Event 推送 (FR-33 FR-34 FR-37) — U、I-stress、E-full
- [x] 6.4 护栏与熔断、紧急停止 (FR-38 FR-39) — U、I-stress（熔断提前结束并记事件样本；停止 < 5 s）、E-full（确认框）
- [x] 6.5 令牌池预热与清零 (FR-64) — U（wipe/zeroize）、I-stress（只有池令牌才通过目标校验，运行后 `pool_count()==0`，SQLite 无令牌）
- [x] 6.6 目录混压与按接口报告 (FR-35) — I-stress（80/20 权重、按接口 P95 与错误率）
- [x] 6.7 Mock 场景联动 (FR-36) — I-mock（预设热切换）、E-full
- [x] 6.8 批次落库、对比、报告导出 (FR-40) — I-stress、E-full

## 批次 7：观测与历史
- [x] 7.1 总览聚合与 7.4 口径（互斥分类、无样本为 null） (FR-49) — I-stress
- [x] 7.2 五类图表、点击钻取、现场快照 (FR-50) — I-stress（钻取过滤口径）、E-full（点击环图/柱/行）
- [x] 7.3 一键直达接口 (FR-51) — E-full
- [x] 7.4 历史筛选、星标、归档、转 Mock、留存清理 (FR-52) — I-flows

## 批次 8：设置、AI、标注器、双语
- [x] 8.1 模型双栏与 keyring (FR-54) — I-stress、E-full
- [x] 8.2 记忆与导出 `.apistein/memory.md` (FR-54) — I-stress、E-full
- [x] 8.3 环境矩阵与网络代理 (FR-55) — E-full（密文不入 SQLite）
- [x] 8.4 护栏、留存、Git 同步、外观 (FR-56) — I-stress（Git 无密钥、无数据集文件）、E-full
- [x] 8.5 AI 副驾、Schema 校验与 Diff、本地兜底 (FR-53 FR-59) — U、I-stress、E-full
- [x] 8.6 截图标注器（真实像素马赛克） (FR-57) — E-full（捕获窗口 840×525，马赛克后块内像素一致）
- [ ] 8.6b 标注器复制到剪贴板、导出 PNG 对话框 — 代码已有，**未自动化验证**
- [x] 8.7 中英双语全界面 (FR-69) — L、E-full（即时切换并写 `app_settings`）

## 批次 9：发布
- [x] 9.1 `cargo check`、`cargo test`、`npm run build` 零错误 (FR-60) — 见下方验证记录
- [x] 9.2 Windows 便携包 `dist-test/APIstein-2.0.0-win-x64.zip` 与 NSIS 安装包 `APIstein_2.0.0_x64-setup.exe`（已构建，**未实际安装运行**）
- [x] 9.3 从解压后的发布包重走试用步骤 — E-golden（默认 `data\` 目录、重启后回放）
- [x] 9.4 英文 README、试用说明、Kiro 开发记录 — 公开版的试用步骤和 Kiro 用法见根目录 `README.md`，逐批验证记录见本文件。

## FR 覆盖索引

| FR | 任务 | FR | 任务 | FR | 任务 |
| --- | --- | --- | --- | --- | --- |
| 01-05 | 2.1 | 26-30 | 5.1 | 49 | 7.1 |
| 06-07 | 2.2 | 31-32 | 5.2 | 50 | 7.2 |
| 08 | 2.3 | 33-34 | 6.3 | 51 | 7.3 |
| 09 | 1.6 | 35 | 6.6 | 52 | 1.5 7.4 |
| 10 | 2.6 | 36 | 6.7 | 53 | 8.5 |
| 11 | 0.4 | 37 | 6.3 | 54 | 8.1 8.2 |
| 12 | 3.3 | 38-39 | 6.4 | 55 | 8.3 |
| 13-16 | 3.4 0.4 | 40 | 6.8 | 56 | 8.4 |
| 17 | 1.6 | 41 | 1.3 4.3 | 57 | 8.6 |
| 18-20 | 3.1 3.2 | 42-44 | 4.1 4.2 | 58 | 0.1 |
| 21 | 1.4 | 45-46 | 4.5 | 59 | 1.7 8.5 |
| 22-23 | 3.5 | 47 | 4.3 | 60 | 0.2 9.1 |
| 24 | 2.4 | 48 | 4.4 | 61-65 | 6.1 6.2 6.5 |
| 25 | 3.3 | | | 66-68 | 5.3 5.4 5.5 |
| 69 | 8.7 | 70 | 1.1 2.4 | 71-73 | 1.2 2.5 |

## 验证记录

第二轮（拖放、短期记忆、数据目录兜底）后的实际结果。构建目录 `CARGO_TARGET_DIR=H:\apistein-target`。

| 命令 | 结果 |
| --- | --- |
| `cd src-tauri; cargo check` | 通过，0 错误 0 警告 |
| `cd src-tauri; cargo test --no-fail-fast` | 66 通过 / 0 失败：单元 50、`golden_path` 1、`mock_engine` 4、`flows` 4、`session_memory` 3、`stress_ai` 4。**注意**：本轮第一次完整运行中 `stress_ai::data_driven_stress_with_token_pool_unique_once_and_history` 失败过一次（`bb0.summary.categories.auth` 为 null，期望 10），之后同一测试单独重跑 4 次、`stress_ai` 整体重跑 8 次、完整 `cargo test` 重跑 2 次均通过，未能复现，原因未定位。已给该断言加上摘要输出，再出现时可直接看到 summary；视为偶发不稳定项，见待验证项 |
| `cd ui; npm run build` | 通过（`vue-tsc --noEmit` + `vite build`） |
| `cd ui; npm run check:i18n` | 通过（568 个键，zh-CN 与 en-US 各 638 条且互相对齐） |
| `e2e/full.mjs`（调试版 exe） | `FULL UI OK`（含拖放、会话记忆、重启后 short=0 新增段） |
| 发布构建 | `tauri build --bundles nsis` 通过，`apistein.exe` 与 `APIstein_2.0.0_x64-setup.exe` 重新生成 |
| `e2e/golden.mjs`（解压后的新发布包 exe，默认 `data\` 目录） | `GOLDEN PATH OK`，`data\apistein.sqlite3` 创建在 exe 旁 |
| `e2e/full.mjs`（解压后的新发布包 exe，`APISTEIN_DATA_DIR` 指向临时目录） | `FULL UI OK` |
| 发布包 | `dist-test/APIstein-2.0.0-win-x64.zip`（10.4 MB，含 README 引用的 4 张截图）、SHA256 见 `dist-test/SHA256.txt`、`APIstein_2.0.0_x64-setup.exe`（未安装运行） |

E2E 将验证截图写入本机的 `docs/screenshots/`，该目录已加入 Git 忽略规则。

## 待验证项

- **真实系统级拖放**（从资源管理器拖目录 / 文件到窗口）：e2e 只在 JS 边界发出 `tauri://drag-enter/over/drop/leave` 事件，未验证系统拖放本身。
- 原生文件/文件夹对话框、PNG 导出对话框、剪贴板图片（测试用路径输入框代替）。
- 数据目录兜底只用单元测试验证（首选路径位于普通文件之下）；未在真实只读安装目录（如 Program Files）实测。
- `stress_ai` 的上述偶发失败一次，未复现，原因未定位。
- 从第二台机器访问 LAN 共享（只在回环地址验证了密钥校验）。
- 真实模型厂商调用（只用本地 OpenAI 兼容桩验证了对话、密钥、Schema、脱敏与 512 KiB 上限；Anthropic 与视觉调用未联网验证）。
- 大规模压测（数百 VU 持续数分钟）与内存剖析；流式路径只在 14 万行单元测试中验证。
- NSIS 安装包未安装运行；Kiro hooks 未在 IDE 中观察触发。
- UI 与原型只做了肉眼截图对比，没有像素级比对。
