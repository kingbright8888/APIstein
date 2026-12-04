---
inclusion: always
---
# 安全与数据边界

- API Key、持久令牌只存系统凭据库（keyring），不进 SQLite 明文、日志、Git 同步文件。
- 写历史、拼 LLM 提示、导出 Git 同步前必须经 `redact`：`Authorization`、`Cookie`、`Set-Cookie`、`X-Api-Key`、`X-Token`、秘密变量值、数据集敏感列 → `[REDACTED]`。
- 压测令牌池只在内存（`Zeroizing<String>`），结束即清零，绝不落盘。
- 导入文档与 OpenAPI URL 只读取规格，不发业务请求。源码扫描：先 `ai.scanPreview` 只读元数据，`ai.scanCode` 必须 `confirmed: true`；排除网关、构建、测试目录和敏感文件。
- Mock 默认绑定 `127.0.0.1`；局域网共享必须校验 `X-APIstein-Mock-Key`；应用退出时停止全部监听并重置共享态。
- 压测目标不是本机或 VU 超阈值时，后端校验 `confirmed_external: true`。
- AI 结构化输出先过 JSON Schema，再经 Diff 由用户确认才写库。
