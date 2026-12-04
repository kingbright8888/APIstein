# APIstein v2.0 设计文档

## 1. 架构

```
Vue 3 (ui/)  --invoke('dispatch',{action,payload})-->  Tauri command  -->  Core::dispatch  -->  模块
     ^                                                                         |
     +---------- Tauri Event: stress:tick / stress:done / mock:log -----------+
```

- `src-tauri/src/lib.rs`：Tauri 入口。注册 `dispatch`、`pick_path`，创建 `Core` 并把事件发射器注入其中。窗口关闭时调用 `Core::shutdown`（停所有 Mock 监听、把 `lan_share` 置 0）。
- `src-tauri/src/core/`：与 Tauri 无关，`Core { db, data_dir, mocks, stress_runs, token_pools, emit }`。测试里用同一个 `Core` 加内存事件收集器。
- 前端不直连任何 HTTP 端口。Mock 的 HTTP 监听只服务被测客户端。

### 模块

| 模块 | 职责 | FR |
| --- | --- | --- |
| `db.rs` | 打开库、WAL/FK、`user_version` 1→4 迁移、迁移前备份、`traffic` 视图 | FR-60 |
| `redact.rs` | 头/JSON/文本脱敏、敏感列识别 | FR-21 FR-48 FR-65 |
| `jsonpath.rs` | 轻量 JSONPath（`$.a.b[0]`、`[*]`、`..key` 取首个） | FR-19 FR-42 |
| `template.rs` | 动态变量、`{{var}}`、`{{data.*}}`、`{{auth.token}}`、`{{req.*}}` 渲染 | FR-62 FR-42 |
| `openapi.rs` | OpenAPI 3.x/Swagger 2.0 解析、示例值生成、OpenAPI 3.0.3 导出、Markdown 导出 | FR-07 FR-70 FR-71 |
| `scanner.rs` | `CodeScanner` trait + `JavaSpringScanner`，排除规则，4 级说明 | FR-01..FR-06 |
| `docimport.rs` | cURL、Postman、Markdown/文本、分块、Token 脱敏 | FR-24 FR-70 |
| `bundle.rs` | `ai.importApiBundle` 草稿、3 态 Diff、`collection.applyBundle` 智能合并 | FR-71 FR-72 FR-73 |
| `requests.rs` | 目录/接口/环境 CRUD、Auth 与变量解析 | FR-17..FR-25 |
| `http.rs` | 发请求、断言、提取、写历史、批量运行 | FR-18..FR-23 |
| `history.rs` | 历史查询、星标、归档、转 Mock | FR-52 |
| `mock.rs` | Axum 多实例、规则匹配、模板、混沌预设、代理透传、LAN 密钥、日志 | FR-41..FR-48 |
| `anomaly.rs` | 派生矩阵、Patch 应用、CSV/JSON 导入、模糊字典、运行（Barrier） | FR-26..FR-32 FR-66..FR-68 |
| `dataset.rs` | 数据集导入/托管/流式读取/消费策略/预览 | FR-61 FR-63 FR-65 |
| `stress.rs` | VU 调度、模型、HDR 直方图、熔断、令牌池、批次落库 | FR-33..FR-40 FR-64 |
| `analytics.rs` | 总览聚合、钻取、批次对比 | FR-49..FR-51 |
| `settings.rs` | `app_settings`、环境变量与 keyring、模型配置、记忆、Git 同步导出 | FR-54..FR-56 |
| `llm.rs` | OpenAI 兼容与 Anthropic 客户端、Schema 校验、离线兜底 | FR-53 |
| `capture.rs` | Windows 窗口截图（GDI），供标注器使用 | FR-57 |

## 2. 数据模型（SQLite）

v1 基线表：`workspace`、`folder`、`request_item`、`environment`、`request_history`、`mock_service`、`mock_route`、`mock_rule`、`mock_log`、`llm_model`、`agent_memory`、`app_settings`、`import_bundle`。
迁移 v1→v2→v3→v4 按方案第 8 章 DDL 执行：
- v2：`mock_route.name/description/source_ref/chaos_preset`、`request_item.description/source_ref/anomaly_cases_json/stress_config_json`。
- v3：`test_run_batch`，`request_history.batch_id/run_kind/error_category`。
- v4：`test_dataset`、`test_fuzz_dict`，`PRAGMA user_version = 4`。

本实现自己定义的 v1 基线表已包含 `request_history` 的 `request_id/request_name/host/path/dur_ms/resp_size/starred/archived_folder/replay_of/note/ts_ms`，`request_item` 的 `op_key/op_sig/mock_route_id`，`mock_log`、`import_bundle`。v2 至 v4 迁移严格按方案第 8 章 DDL 执行。
- `traffic` 视图：把 `request_history` 与 `mock_log` 统一为（id, ts_ms, run_kind, method, host, path, status, dur_ms, error_category, target_id, name, batch_id, source）。Mock 行的 `name` 取路由名。
- 迁移前备份文件：`data/backups/apistein-v{from}-{yyyymmddHHMMSS}.sqlite3`。
- 压测样本全量落库（每次调用一行瘦身快照，无请求头与请求体，只有错误响应保留 512 字符），单批上限 20 万行，超出后只保留错误行并在摘要中标 `samples_truncated`。聚合指标由内存中的 HDR 直方图给出，写入 `test_run_batch`。
### 状态分类（`error_category`）

`ok`（2xx/3xx）、`bad_request`（400）、`auth`（401/403）、`rate_limit`（429）、`server_error`（5xx）、`timeout`（无响应/断连）、`assert`（有响应但断言失败）、`client_other`（其他 4xx）、`none`（未分类）。互斥，优先级：`timeout` > 状态码类 > `assert`。

## 3. IPC

统一入口 `dispatch(action, payload) -> { ok, data?, error? }`。错误统一为 `{ code, message }`。动作名沿用方案第 9 章，并补充以下实现用动作（同一前缀）：

`collection.list/saveRequest/deleteRequest/saveFolder/deleteFolder/importOpenApiFile`、`env.list/save/setActive`、`http.send/runSuite`、`history.list/get/replay/star/archive/toMock`、`mock.listServices/saveService/start/stop/listRoutes/saveRoute/deleteRoute/saveRule/deleteRule/setPreset/logs/clearLogs/importFromRequests`、`analytics.compare/exportReport`、`settings.get/save/models/saveModel/deleteModel/testModel/memory/saveMemory/deleteMemory/exportMemory/gitSync`、`ai.chat/ask/generateDataset/explainAssertion/clearSession`、`app.statPath`、`capture.window`。

## 4. 关键设计

### 4.1 首批主流程
1. `collection.importOpenApiFile`（或 `ai.parseDoc{kind:'openapi_file'}`）读取本地文件，输出候选接口（来源、置信度）。
2. `ai.importApiBundle` 生成审阅草稿（离线 0 Token）：每个接口带 `{{baseUrl}}`、示例 Body、基础断言、初始异常用例。
3. `collection.applyBundle{confirmed:true}` 写 `folder/request_item/mock_service/mock_route/mock_rule`，路由 `name/description/source_ref` 与接口一致，并在 `request_item.mock_route_id` 双向关联。
4. `mock.start` 起 Axum 监听；环境 `Mock` 的 `baseUrl` 指向该端口。
5. `http.send` 渲染变量 → Reqwest → 断言/提取 → 脱敏快照 → `request_history`。
6. `history.get/replay` 读取快照；回放按快照重发并写新历史，不改动原快照（不可变）。

### 4.2 Mock 引擎
- 每个 `mock_service` 对应一个 `TcpListener` + `axum::Router` fallback handler。路由表在内存中以 `Arc<RwLock<ServiceRuntime>>` 保存，`mock.saveRoute/setPreset` 写库后刷新内存，热生效。
- 匹配顺序：路径（含 `{id}`、`:id` 参数）→ 方法 → 规则链（按 `ord`，AND/OR 条件，首个命中）。未命中且开启透传则转发上游，否则 404。
- 混沌：`delay_min/max`、`fault_rate`、`fault_statuses`、`once_status`（`AtomicBool` 的 compare_exchange 保证只触发一次）、`hang`。预设 `normal/slow/jitter/once503/danger35`。
- LAN：`lan_share=1` 时绑 `0.0.0.0`，所有请求校验 `X-APIstein-Mock-Key`；关闭应用与启动时把 `lan_share` 置 0。

### 4.3 压测引擎
- `StressConfig { vu, duration_s | total_requests, qps_limit, model, ramp_s, spike, timeout_ms, circuit_threshold }` + `StressParamConfig`。
- 每个 VU 一个 Tokio 任务；`active_vus(t)` 决定阶梯/峰值下哪些 VU 在发压。共享 `reqwest::Client`。
- 采样管道：任务把 `Sample` 发给聚合任务；聚合任务维护 `hdrhistogram`、1 秒窗口熔断器、每 250 ms 发 `stress:tick`，结束时批量事务写入 `request_history`（瘦身快照）与 `test_run_batch`。
- 熔断：`CircuitBreaker::observe(total, errors)`，窗口样本 ≥ 20 且错误率 ≥ 阈值，连续 2 个窗口则触发。
- 数据集：`DatasetSource` 有 `Memory(Arc<Vec<Row>>)` 与 `Stream(path)` 两种；4 种策略在 `Consumer::next(vu, rng)` 实现；`per_vu` 在流式模式下启动时只扫描一次，取回 `[1..VU]` 对应行。
- 令牌池：`Vec<Zeroizing<String>>`，在 `stress.stop`、正常结束、出错路径都 `drop`。

### 4.4 脱敏
所有写入点统一调用 `redact::headers/body/value`。敏感头集合 = 内置 + `app_settings(history.sensitive_headers)`。JSON 体中键名匹配 `password|passwd|token|secret|apikey|api_key|cookie|authorization` 的值替换为 `[REDACTED]`。已解析的环境秘密变量值也按值替换。

### 4.5 前端
- Pinia stores：`app`（视图、导航栈、主题、语言、草稿 `draftMap`、对话框）、`workspace`（目录、接口、环境、Mock、数据集）、`runtime`（压测实时帧、Mock 日志）。
- 视图：`AgentView`、`ApiView`（Debug/Anomaly/Stress 三个子组件）、`FolderRunnerView`、`MockView`、`HistoryView`、`MonitorView`、`SettingsView`（7 个分类组件）。
- 全局组件：`TopBar`、`ActivityBar`、`SideBar`、`CommandPalette`、`CopilotDrawer`、`Annotator`、`StatusBar`、各类 Modal。
- i18n：`zh-CN` 与 `en-US` 两个 TS 词典，`t(key)` 响应式；切换写 `app_settings(ui.locale)`。
- 图表：手写 SVG（曲线、环图用独立圆弧 path、直方图），每个可点击元素带钻取回调。

## 5. 决策记录（范围或交互取舍）

| 编号 | 条款 / 视图 | 选项 | 采用与理由 |
| --- | --- | --- | --- |
| D1 | FR-30 超时断连 / 异常矩阵 | ①真实 TCP 断连 ②长延迟（超过客户端超时）模拟 | 采用②。Axum 不便中途丢连接，②在客户端表现为 `timeout`，口径一致。 |
| D2 | FR-57 / 标注器 | ①GDI 截取应用窗口 ②DOM 转图 ③仅导入图 | 采用①，辅以导入图。无需第三方库，真实像素。 |
| D3 | FR-65 / > 5 MiB JSON 数组 | ①拒绝并提示转 JSONL ②自写流式切分 | 采用②，对象级切分，内存恒定。 |
| D4 | FR-40 / 导出压测报告 | ①Markdown ②HTML | 采用①，便于 Git 与评审。 |
| D5 | FR-53 / 无模型 | ①仅提示未配置 ②本地规则兜底 | 采用②：诊断、补断言、造数在无模型时走本地规则，标注 `本地规则`。 |
| D6 | FR-70 / 截图识图 | ①必须多模态模型 ②无模型时提示 | 采用②：无多模态模型时给出可操作的错误提示，不伪造识别结果。 |
| D7 | FR-12 / 草稿 | ①仅内存 ②内存 + 会话内重启恢复 | 采用①，与方案 `draftMap` 一致。 |
| D9 | FR-63 / 大文件流式 CSV | ①支持带换行的引号字段 ②按行解析 | 采用②。>5 MiB 的 CSV 按行流式读取，单元格内换行不支持，导入时按行计数；≤5 MiB 的托管文件不受此限。 |
| D10 | FR-01 / 智能体导入区拖放 | ①只提供选择目录与输入路径 ②再加原生拖放 | **已更新，采用②**。`App.vue` 用 Tauri 2 `getCurrentWebview().onDragDropEvent` 取得真实路径（WebView2 的 DOM 事件拿不到），拖入时 `app.dragging` 显示全窗口遮罩并高亮导入卡（`drop-hot`）。落下后由 `agent.ingestDrop` 调用 `app.statPath`（只读 `metadata`；文件最多嗅探前 64 KiB，目录内容不读）分类：**目录** → 切到「本地代码目录」、填路径、只调用 `ai.scanPreview`，停在确认卡，`ai.scanCode` 仍必须 `confirmed: true`，不会直接扫描；**OpenAPI（.json/.yaml/.yml）** → 切到 OpenAPI 页签、填路径并解析；**Postman（含 `_postman_id` 或 `item` 的 .json）** → Postman 页签；**.md/.txt** → 文档页签；其他类型提示不支持。一次只处理第一个项目。真实的系统级拖放无法自动化，e2e 在 JS 边界发出同名 Tauri 事件（`tauri://drag-enter/over/drop/leave`），真实拖动列入人工验证。 |
| D13 | FR-54 / 短期会话记忆 | ①与长期记忆同样落库保留 ②只在本次运行有效，退出或清空即丢弃 | 采用②。会话边界 = 当前应用进程生命周期 + 副驾驶「清空当前会话」按钮。`scope='short'` 的行在 `Core::open` 与 `Core::shutdown` 删除（覆盖崩溃后重启），`memory.md` 与 Git 同步只导出 `scope='long'`。副驾驶在内存中保留最近 6 轮对话（`Core.chat_buffer`，不落盘），写入前与注入提示前都经 `redact_for_llm`，且仅在 `memory.short` 开启时记录和注入；关闭该开关或点「清空当前会话」（`ai.clearSession`）立即清空缓冲和短期记忆行。对副驾驶说「临时记住：…」/ `remember for this session: …` 写入短期记忆。 |
| D14 | FR-60 / 数据目录 | ①发布版固定 exe 旁 `data\` ②先探测可写，不可写回退 | 采用②。`resolve_data_dir()`：`APISTEIN_DATA_DIR` 优先；调试版 `%LOCALAPPDATA%\APIstein-dev\data`；发布版优先 `exe 目录\data`，用 `util::choose_data_dir` 创建并删除探测文件，失败则回退 `%LOCALAPPDATA%\APIstein\data`（例如装在 Program Files 时）。设置 > 存储页显示实际路径。 |
| D11 | FR-37 / 压测样本 | ①只存聚合 ②全量瘦身样本 | 采用②，使观测钻取能定位到单次调用；见上文上限。 |
| D12 | FR-53 / 模型协议 | ①只支持 OpenAI 兼容 ②再加 Anthropic Messages | 采用②。Gemini、DeepSeek、Ollama、LM Studio 走 OpenAI 兼容端点。 |
| D8 | 打包 | ①NSIS 安装包 ②便携 ZIP | 同时尝试；以便携 ZIP 为主交付物，因其免安装、数据目录与方案第 8 章一致。 |

## 6. 测试策略

- Rust 集成测试在临时目录建 `Core`，用真实 SQLite 与真实 Axum Mock + Reqwest 走完整链路（首批主流程、重启后回放、迁移、熔断、数据集、Mock 规则、LAN 密钥、一次性 503 并发）。
- 单元测试覆盖解析器、模板、JSONPath、脱敏、熔断器、消费策略。
- UI 验证：打包后的 exe 开启 WebView2 远程调试端口，Playwright 经 CDP 驱动真实界面，截图与原型比对，并用 SQLite 读取核对写入。
