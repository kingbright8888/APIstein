# APIstein v2.0 需求文档

来源：`docs/APIstein技术方案v2.0.md` 第 4 章（FR-01 至 FR-73）、第 7 至 9 章；界面依据 `docs/prototype/apistein-v2.0-prototype.html`。
每条需求写成 EARS 句式，末列标注验证方式：

- **RT**：`cargo test` 中的 Rust 集成测试（真实 SQLite、真实 Axum Mock、真实 Reqwest）。
- **UT**：Rust 单元测试。
- **UI**：在打包后的桌面应用中经真实 Tauri `invoke('dispatch')` 操作，并核对 SQLite。
- **BLD**：构建命令（`cargo check`、`npm run build`）。

## 0. 首批主流程（离线、无模型密钥）

WHEN 用户导入本地虚构订单 OpenAPI 文件并勾选接口，THE SYSTEM SHALL 创建接口目录与关联 Mock，启动本地 Mock，发送请求并把脱敏快照写入 SQLite `request_history`，重启应用后仍能从历史读取并回放该快照。
覆盖：FR-21、FR-41、FR-52、FR-58、FR-59、FR-60、FR-70、FR-71。

## 1. 源码只读扫描、规格整理与强制业务说明

| 编号 | EARS 验收 | 验证 |
| --- | --- | --- |
| FR-01 | WHEN 用户选择 Java/Spring Boot 目录，THE SYSTEM SHALL 只读扫描全部业务 Controller，发送 0 条业务请求且不改动仓库文件。本仓库补充：用户把本地目录拖进窗口时，THE SYSTEM SHALL 切到「本地代码目录」、填入路径并只做只读探测，显示确认卡，用户确认前不读取文件内容；拖入 OpenAPI / Postman / 文档文件时切到对应页签并解析（决策 D10）。 | RT |
| FR-02 | WHEN 扫描时，THE SYSTEM SHALL 排除 `gateway`、`*-gateway`、`ws-gateway` 模块及 `.git/target/build/node_modules/src/test/evidence/deploy` 目录，并在界面列出被排除的网关模块。 | RT UI |
| FR-03 | WHEN 扫描时，THE SYSTEM SHALL 屏蔽 `.env*`、`*secret*`、`*key*`、`*credential*`、`*password*`、`*.pem`、`*.p12`、`application-prod.*`，其内容不进入大纲、导出文件或 LLM 上下文。 | RT |
| FR-04 | THE SYSTEM SHALL 提取类级与方法级 `@RequestMapping`、`@Get/Post/Put/Patch/DeleteMapping`（含 `:action` 路径、多路径数组、`consumes/produces`）和显式状态码。 | UT RT |
| FR-05 | THE SYSTEM SHALL 提取 `@PathVariable`、`@RequestParam`（`required/defaultValue`）、`@RequestHeader`、`@RequestBody` 的 DTO/record/Lombok 字段、`body.get("field")` 与 `ApiResponse.ok(...)` 信封。 | UT RT |
| FR-06 | THE SYSTEM SHALL 依次用 `@Operation/@ApiOperation/@Tag`、JavaDoc、鉴权/幂等/状态码线索、语义推断（标 `语义推断`）生成中文名称与说明，任何结果都带可读说明。 | UT |
| FR-07 | WHEN 扫描完成，THE SYSTEM SHALL 生成 OpenAPI 3.0.3（含 `x-apistein-*` 扩展），支持导出 `.openapi.json` 与 `.md`，且导出的 JSON 可无损重新导入。 | RT |
| FR-08 | WHEN 对话中出现本机路径，THE SYSTEM SHALL 先 `ai.scanPreview` 并弹确认卡；`ai.scanCode` 缺少 `confirmed: true` 时拒绝，确认前读取文件内容 0 次。 | RT UI |
| FR-09 | THE SYSTEM SHALL 提供「导入 → 全屏勾选接口 → 审阅并启动」三步向导，步骤 2 支持子模块筛选、搜索、源码/DTO 溯源弹窗。 | UI |
| FR-10 | WHEN 勾选接口，THE SYSTEM SHALL 支持离线按 DTO 建基础 Mock（0 Token，Schema 校验）与 AI 生成多分支 Mock（输入 ≤ 512 KiB），审阅后写入 SQLite 并启动 Mock。 | RT UI |

## 2. 零 Tab 单焦交互、自动草稿与导航

| 编号 | EARS 验收 | 验证 |
| --- | --- | --- |
| FR-11 | THE SYSTEM SHALL 锁定 `100vh`，不出现顶部多 Tab 栏；点击接口、目录、Mock 路由或历史时主画布切换为该单一对象。 | UI |
| FR-12 | WHEN 用户修改未保存就切换对象，THE SYSTEM SHALL 在切回时保留全部草稿，侧栏显示 6px 蓝点；`Ctrl+S` 保存落库后蓝点消失。 | UI |
| FR-13 | THE SYSTEM SHALL 提供 `←/→`（`Alt+←/→`）访问历史栈，最多保留 50 步。 | UT UI |
| FR-14 | WHEN 按 `Ctrl+K`，THE SYSTEM SHALL 弹出命令面板，按中文名、路径、Mock 路由名、历史模糊检索，回车定位。 | UI |
| FR-15 | THE SYSTEM SHALL 以中文业务名为第 1 行、`Method + 真实路径` 为第 2 行展示接口与 Mock 路由；低频 Mock 操作收进 `···` 菜单。 | UI |
| FR-16 | THE SYSTEM SHALL 默认隐藏滚动条，悬停显示 5px 细滑块；支持 `glacier`、`aurora`、`sapphire` 主题并记忆。 | UI |

## 3. 单接口常规调试与目录批量运行器

| 编号 | EARS 验收 | 验证 |
| --- | --- | --- |
| FR-17 | THE SYSTEM SHALL 提供「常规调试 / 异常测试 / 压力测试」三段切换，三者共享接口的 URL、环境、Auth、Headers、Body。 | UI |
| FR-18 | THE SYSTEM SHALL 提供 Params（与 URL 双向同步）、Headers（区分继承与自定义）、Auth（No Auth/Bearer/API Key/Basic，密钥走凭据槽）、Body（none/form-data/urlencoded/raw/binary + 格式化 JSON + AI 造数）、断言。 | RT UI |
| FR-19 | THE SYSTEM SHALL 支持 JSONPath/Header 变量提取写入当前环境，并支持上下/左右分栏。 | RT UI |
| FR-20 | THE SYSTEM SHALL 在响应区提供 Body(Pretty/Raw)、Headers、断言结果（`2` 与 `"2"` 严格区分，失败项可 AI 解释）、脱敏后的原始请求、一键转 Mock 路由。 | RT UI |
| FR-21 | WHEN 用户点击发送（或 `Ctrl+Enter`），THE SYSTEM SHALL 写入不可变脱敏快照到 `request_history` 并更新观测指标。 | RT UI |
| FR-22 | THE SYSTEM SHALL 在目录节点提供「批量/混压」入口，并在「批量功能运行」与「多接口按权重混合压测」间切换。 | UI |
| FR-23 | THE SYSTEM SHALL 支持勾选子集、顺序执行、实时进度与通过率、点击行看报文/响应/逐条断言，并可跳入单接口精调。 | RT UI |
| FR-24 | WHEN 用户粘贴 cURL，THE SYSTEM SHALL 本地解析 Method/URL/Headers/Body，认证头提示脱敏，发送 0 条业务请求。 | UT RT |
| FR-25 | THE SYSTEM SHALL 在顶栏提供可就地编辑的中文名称、用途说明与源码定位，写入 `request_item.description/source_ref`。 | RT UI |

## 4. 异常测试矩阵

| 编号 | EARS 验收 | 验证 |
| --- | --- | --- |
| FR-26 | WHEN 进入异常测试，THE SYSTEM SHALL 本地分析 Auth/Headers/Path/Query/Body，零网络调用派生以 Patch 覆写存储的用例；基准变更后自动继承。 | RT |
| FR-27 | THE SYSTEM SHALL 派生移除 Authorization、伪造过期/非法 Token、越权角色头用例，预期 `401/403`。 | UT |
| FR-28 | THE SYSTEM SHALL 派生缺失必填、类型错乱、负值、2048 字符超长、非法 JSON、空 Body、超大 Payload 用例。 | UT |
| FR-29 | WHEN 接口含 `Idempotency-Key` 或为写接口，THE SYSTEM SHALL 提供 N 并发（默认 10）经 Tokio Barrier 同时发出的同键用例。 | RT |
| FR-30 | THE SYSTEM SHALL 支持联动关联 Mock 的 `慢接口 1.5s`、`503 抖动`、`超时断连` 用例。 | RT |
| FR-31 | WHEN 用户运行全量体检，THE SYSTEM SHALL 逐条给出 `✓ 拦截正常`、`⚠ 慢响应告警`、`✕ 存在风险`，并允许 AI 补充与手工增删改。 | RT UI |
| FR-32 | THE SYSTEM SHALL 把运行结果存为 `test_run_batch(run_kind='anomaly')`，每次调用样本写入 `request_history`。 | RT |

## 5. 高并发压力测试与安全熔断

| 编号 | EARS 验收 | 验证 |
| --- | --- | --- |
| FR-33 | THE SYSTEM SHALL 复用当前接口，由 Tokio 池驱动固定并发、阶梯加压、峰值冲击三种模型。 | RT |
| FR-34 | THE SYSTEM SHALL 支持 VU、时长或总请求数、可选 QPS 上限，以及动态变量与数据集参数化。 | RT |
| FR-35 | THE SYSTEM SHALL 对目录做多接口按权重混合压测，权重归一化校验，可绑定数据集，报告按接口拆 P95 与错误率。 | RT |
| FR-36 | THE SYSTEM SHALL 在压测面板提供联动 Mock 场景（正常/慢 1.5s/抖动 503·429/高危 35%），热切换关联路由混沌配置。 | RT UI |
| FR-37 | WHILE 压测运行，THE SYSTEM SHALL 每 250–500 ms 推送 QPS、P50/P95/P99、错误率、完成数、曲线点、状态环图与洞察。 | RT UI |
| FR-38 | WHEN 目标非本机或 VU 超过阈值（默认 100）且未带 `confirmed_external: true`，THE SYSTEM SHALL 拒绝启动。 | UT RT |
| FR-39 | WHEN 用户紧急停止，THE SYSTEM SHALL 立即取消任务；WHEN 5xx/超时错误率连续超过阈值（默认 30%）且窗口样本 ≥ 20，THE SYSTEM SHALL 熔断并记录事件样本。 | UT RT |
| FR-40 | THE SYSTEM SHALL 把每次压测存为 `run_kind='stress'`，支持任选两批并排对比并导出报告。 | RT UI |

## 6. 真实业务 Mock 引擎

| 编号 | EARS 验收 | 验证 |
| --- | --- | --- |
| FR-41 | THE SYSTEM SHALL 支持多端口独立 Axum Mock，默认只绑 `127.0.0.1`，支持启停、`base_path`、局域网共享（校验 `X-APIstein-Mock-Key`）与代理透传。 | RT |
| FR-42 | THE SYSTEM SHALL 提供匹配条件（AND/OR，Path/Query/Header/Body JSONPath/正则/存在/不存在/比较）、响应体模板（`{{req.*}}`、`{{$uuid}}`、`{{$isoDate}}`、`{{$faker.*}}`）、响应头、慢接口与混沌四个子 Tab。 | UT RT UI |
| FR-43 | THE SYSTEM SHALL 提供 4 档预设，切换即热生效并与压测/异常页联动。 | RT |
| FR-44 | THE SYSTEM SHALL 让一次性 503 在并发下只命中一次并自动撤销，日志记录该次命中。 | RT |
| FR-45 | THE SYSTEM SHALL 在路由顶栏副标题就地编辑名称与说明，并显示 `source_ref`。 | RT UI |
| FR-46 | THE SYSTEM SHALL 把入站日志默认收起为 34px 底条，展开后流式显示，支持「AI 转规则」与「载入调试器重放」。 | UI |
| FR-47 | THE SYSTEM SHALL 拒绝同服务内同方法同路径的路由；关闭应用时停止全部监听并重置局域网共享态。 | RT |
| FR-48 | WHEN 规则含敏感匹配值或响应头，THE SYSTEM SHALL 交给 keyring 托管，库内只存引用。 | RT |

## 7. 观测、历史、AI 副驾与设置

| 编号 | EARS 验收 | 验证 |
| --- | --- | --- |
| FR-49 | THE SYSTEM SHALL 在观测聚合调试、异常、压测与 Mock 入站流量，展示洞察条、4 张 KPI 卡和 5 种图（双轴曲线、环图、直方图、健康榜、批次对比）。 | RT UI |
| FR-50 | WHEN 用户点击曲线时间列、环图扇区或直方图慢柱，THE SYSTEM SHALL 过滤并滚动高亮明细表；点击明细行打开脱敏现场快照。 | UI |
| FR-51 | THE SYSTEM SHALL 从健康榜或快照一键直达该接口的调试、异常或压测页。 | UI |
| FR-52 | THE SYSTEM SHALL 在历史中心支持时间轴、来源、状态码段、星标筛选，只读预览、载入画布重放、归档与转 Mock。 | RT UI |
| FR-53 | THE SYSTEM SHALL 提供默认收起的 AI 副驾（`Ctrl+I`，<1280px 悬浮），支持造数/补断言/排障、Mock 生成、压测诊断、贴路径触发确认卡，所有改动经 Schema 校验与 Diff 确认。 | RT UI |
| FR-54 | THE SYSTEM SHALL 提供设置 ①AI 大模型双栏（6 厂商预设、Key 入 keyring、Temperature、Max Tokens、Vision、测试连接）与 ②AI 双层记忆（三开关、分类增删启停、导出 `.apistein/memory.md`）。本仓库补充：短期会话记忆只在本次运行有效（进程生命周期或「清空当前会话」），重启后 `scope='short'` 为 0，`memory.md` 只含长期记忆；副驾驶最多带最近 6 轮已脱敏对话，关闭 `memory.short` 立即清空（决策 D13）。 | RT UI |
| FR-55 | THE SYSTEM SHALL 提供 ③环境变量矩阵（多环境、密文入 keyring）与 ④网络/SSL/代理（忽略自签证书、HTTP/SOCKS5 代理、超时、Mock 起始端口）。 | RT UI |
| FR-56 | THE SYSTEM SHALL 提供 ⑤压测护栏（VU 阈值、熔断红线、外部域名确认）、⑥SQLite/留存/脱敏头/Git 同步、⑦外观语言快捷键，并实时同步到压测页。 | RT UI |
| FR-57 | THE SYSTEM SHALL 提供 Canvas 截图标注器（`Ctrl+Shift+A`）：捕获工作区或导入图，红框、箭头、序号、文字、真实像素马赛克，撤销、清空、复制、导出 PNG、发多模态 AI。 | UI |
| FR-58 | THE SYSTEM SHALL 不开放管理 HTTP 端口，前端经 `invoke('dispatch')` 通信，压测帧经单向 Event。 | UI BLD |
| FR-59 | WHEN 断网或未配置模型，THE SYSTEM SHALL 仍可用扫描、离线建 Mock、调试、异常、压测、观测、回放与 Mock。 | RT UI |
| FR-60 | THE SYSTEM SHALL 在升级前备份 SQLite，并支持 `user_version 1→2→3→4`；`cargo check`、`cargo test`、`npm run build` 零错误。本仓库补充：发布版数据目录优先 `exe 目录\data`，不可写时回退 `%LOCALAPPDATA%\APIstein\data`（决策 D14）。 | RT BLD |

## 8. v2.0 数据驱动与多源导入

| 编号 | EARS 验收 | 验证 |
| --- | --- | --- |
| FR-61 | THE SYSTEM SHALL 管理命名的工作区共享数据集，单接口压测、混压与异常测试可下拉复用，并支持压测弹窗内就地导入。 | RT UI |
| FR-62 | THE SYSTEM SHALL 在 URL、Query、Headers、Body 渲染 `{{$uuid}}`、`{{$timestamp}}`、`{{$seq}}`、`{{$vu}}`、`{{$iter}}`、`{{$randomPhone}}`、`{{$randomInt(min,max)}}`。 | UT |
| FR-63 | THE SYSTEM SHALL 导入 CSV/JSON/JSONL，提供模板下载与 AI 仿真造数，通过 `{{data.列名}}` 引用，支持 `sequential_loop`、`per_vu`、`random`、`unique_once`，`unique_once` 耗尽后优雅结束。 | UT RT |
| FR-64 | WHEN 开启前置登录预热，THE SYSTEM SHALL 按数据集账号行换取 Token 入纯内存池（`{{auth.token}}`），结束即清零，不落盘 SQLite、历史或日志。 | UT RT |
| FR-65 | THE SYSTEM SHALL 把 ≤ 5 MiB 文件托管到 `data/datasets/`（记录 SHA256 与行数），> 5 MiB 只存路径并流式读取；敏感列预览 `••••••`，写历史与发 LLM 前为 `[REDACTED]`；预览最多 20 行。 | UT RT |
| FR-66 | THE SYSTEM SHALL 提供异常用例 Patch 编辑器，可改变异类型、目标路径、变异值、预期码，并显示相对基准的 Diff。 | UI |
| FR-67 | THE SYSTEM SHALL 导入 CSV/JSON 负向用例表（含模板），预览后批量追加，校验变异类型白名单。 | UT RT |
| FR-68 | THE SYSTEM SHALL 内置 4 套模糊字典并支持 `.txt` 词表，按目标字段与预期码批量展开用例。 | UT RT |
| FR-69 | THE SYSTEM SHALL 内置 `zh-CN` 与 `en-US` 词典，设置页与 `···` 菜单均可免重启切换，持久化到 `app_settings(ui.locale)`。 | UI |
| FR-70 | THE SYSTEM SHALL 统一导入源码目录、OpenAPI 3.x/Swagger 2.0（文件或 URL，只拉规格）、Markdown/TXT/粘贴文本/截图、Postman 与 cURL，送 AI 前脱敏 Token，长文档按章节分块。 | RT UI |
| FR-71 | WHEN 勾选接口，THE SYSTEM SHALL 默认同时生成接口目录与关联 Mock，支持离线秒建与 AI 增强；接口带 `{{baseUrl}}`、仿真 Body、Auth/Headers、基础断言、初始异常用例与中文说明。 | RT UI |
| FR-72 | WHEN 二次导入，THE SYSTEM SHALL 按 `(Method + 标准化路径)` 标注 `新增/智能合并/无变化`，默认保留 Auth、自定义断言、异常矩阵、压测配置，并提供「仅新增」「新目录」。 | RT UI |
| FR-73 | WHEN 识别到登录接口返回 `accessToken/token`，THE SYSTEM SHALL 提供可勾选的变量提取建议；接口侧栏在 `+ 新建` 旁提供导入浮层（cURL、OpenAPI、直达智能体）。 | RT UI |

## 9. 非功能与口径

- 指标口径遵循方案 7.4：文档解析、源码扫描、令牌池预热、AI 调用、被取消未发出的请求不计入业务流量；状态分类互斥；样本数为 0 时耗时显示 `—`。
- 脱敏：`Authorization`、`Cookie`、`Set-Cookie`、`X-Api-Key`、`X-Token` 与用户追加的敏感头，在历史、LLM 提示、Git 同步、截图 AI 中均不出现明文。
- 离线可用：所有首批流程不依赖网络与模型密钥。
- Windows x64，WebView2 运行时；中文为默认界面语言。
