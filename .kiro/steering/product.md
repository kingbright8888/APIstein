---
inclusion: always
---
# APIstein 产品与范围

- APIstein v2.0 是 Windows x64 本地优先桌面应用：OpenAPI/源码/文档导入、真实 Mock、Postman 级调试、异常矩阵、数据驱动压测、观测、历史回放。
- 设计依据只有两份：`docs/APIstein技术方案v2.0.md`（功能 FR-01..FR-73、引擎口径、DDL、IPC）和 `docs/prototype/apistein-v2.0-prototype.html`（布局、主题、交互）。应用代码全部新写，原型只作视觉与交互参照，其样例数据仅可作测试夹具。
- 方案第 10 章 M1–M5「已完成基线」不代表本仓库完成度；每项功能以本仓库的实现和验证为准。
- 首批主流程（离线、无模型密钥）：导入本地 OpenAPI → 选接口 → 建并启动 Mock → 发送请求 → 从 SQLite 读脱敏历史 → 回放。夹具用虚构订单接口。
- 范围或交互出现取舍时，在 `design.md` 的「决策记录」写明条款、视图、编号选项与建议，不静默改范围。
